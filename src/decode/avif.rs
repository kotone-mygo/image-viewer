//! AVIF still images: `avif-parse` for the container gate and `avif-decode`
//! (`rav1d`, pure Rust) for pixels (spec v1.1 §4.2).
//!
//! Known v1.1 limitations (spec v1.1 §4.7): animation (`avis` / sequence) is
//! `Unsupported`, `irot` / `imir` are not applied (a 90° file opens with the
//! unrotated size), and ICC is not read (sRGB is assumed). EXIF orientation
//! still comes from `read_metadata` (kamadak-exif) and is passed through
//! untouched; pixels stay in stored orientation.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, RenderRequest, Size, SourceMeta, ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, corrupt, frame, io_error, meta};

/// `avif-parse` refuses the `avis` major brand with its own message; the
/// contract wants a stable detail, so animation is normalised to this.
const ANIMATION_DETAIL: &str = "animation";

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let data = std::fs::read(path).map_err(|e| io_error(path, &e))?;
    // Detect animation before parsing: avif-parse only checks the major brand,
    // while a sequence can also show up as a top-level `moov` box.
    if is_sequence(&data) {
        return Err(animation_error());
    }
    // Decoding in `open` lets `SourceMeta.size` be the *decoded* size and
    // surfaces corrupt payloads at open time; `frame(0)` then reuses it.
    let (rgba8, size) = decode_container(&data, path)?;
    let frame = frame(size.w, size.h, rgba8, metadata.orientation, None, None);
    let meta = meta(
        Format::Avif,
        size,
        metadata.orientation,
        None, // ICC is not read (spec v1.1 §4.7).
        1,
        Vec::new(),
        Capabilities::default(),
    );
    Ok(Box::new(AvifSource {
        path: path.to_path_buf(),
        meta,
        frame: Some(frame),
        exif: metadata.exif,
    }))
}

struct AvifSource {
    path: PathBuf,
    meta: SourceMeta,
    frame: Option<Frame>,
    exif: Option<Arc<[u8]>>,
}

impl ImageSource for AvifSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(ViewerError::internal("AVIF has a single frame"));
        }
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        // `Fast` is `Full`: AVIF has no reduced decode (spec v1.1 §4.2).
        let data = std::fs::read(&self.path).map_err(|e| io_error(&self.path, &e))?;
        if is_sequence(&data) {
            return Err(animation_error());
        }
        let (rgba8, size) = decode_container(&data, &self.path)?;
        if size != self.meta.size {
            return Err(corrupt(format!(
                "AVIF frame size changed from {}x{} to {}x{}",
                self.meta.size.w, self.meta.size.h, size.w, size.h
            )));
        }
        Ok(frame(
            size.w,
            size.h,
            rgba8,
            self.meta.orientation,
            None,
            None,
        ))
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

fn decode_container(data: &[u8], path: &Path) -> Result<(Vec<u8>, Size), ViewerError> {
    // Step 1: container metadata only. This gives the announced dimensions for
    // the 375 MP gate before rav1d allocates anything (research #15 §11.4).
    //
    // avif-parse asserts inside `skip_box_remain` on some truncated files
    // (e.g. a halved `trunc-half.avif`), so parser panics are mapped to
    // `Corrupt`: the input triggered them, they are not decoder bugs.
    let parsed = catch_unwind(AssertUnwindSafe(
        || -> avif_parse::Result<avif_parse::AV1Metadata> {
            let mut reader = data;
            let avif = avif_parse::AvifData::from_reader(&mut reader)?;
            avif.primary_item_metadata()
        },
    ));
    let announced = match parsed {
        Ok(Ok(metadata)) => metadata,
        Ok(Err(error)) => return Err(map_parse_error(path, error)),
        Err(payload) => {
            return Err(corrupt(format!(
                "AVIF container is malformed or truncated: {}",
                panic_message(&payload)
            )));
        }
    };
    let announced_size = Size::new(
        announced.max_frame_width.get(),
        announced.max_frame_height.get(),
    );
    check_size(announced_size, Format::Avif)?;

    // Step 2: decode with rav1d (it re-parses the container, ~1 ms). A decoder
    // panic is an `Internal` error, never a crashed viewer (spec v1.1 §3.6).
    let decoded = catch_unwind(AssertUnwindSafe(|| {
        avif_decode::Decoder::from_avif(data).and_then(|decoder| decoder.to_image())
    }));
    let image = match decoded {
        Ok(Ok(image)) => image,
        Ok(Err(error)) => return Err(map_decode_error(path, error)),
        Err(payload) => {
            return Err(ViewerError::internal(format!(
                "AVIF decoder panicked: {}",
                panic_message(&payload)
            )));
        }
    };
    to_rgba8(image)
}

/// Panic payload for the log line (the banner stays generic, §3.6).
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic".to_owned()
    }
}

fn map_parse_error(path: &Path, error: avif_parse::Error) -> ViewerError {
    match error {
        avif_parse::Error::Unsupported(detail) if is_animation_message(detail) => animation_error(),
        avif_parse::Error::Unsupported(detail) => ViewerError::Unsupported {
            format: Format::Avif,
            detail: detail.to_owned(),
        },
        avif_parse::Error::Io(error) => io_error(path, &error),
        avif_parse::Error::OutOfMemory => ViewerError::ResourceLimit {
            limit: "memory",
            actual: 0,
        },
        // InvalidData / UnexpectedEOF / NoMoov: malformed or truncated file.
        other => corrupt(other),
    }
}

fn map_decode_error(path: &Path, error: avif_decode::Error) -> ViewerError {
    match error {
        avif_decode::Error::Io(error) if error.kind() == std::io::ErrorKind::OutOfMemory => {
            ViewerError::ResourceLimit {
                limit: "memory",
                actual: 0,
            }
        }
        avif_decode::Error::Io(error) => io_error(path, &error),
        avif_decode::Error::Avif(error) => map_parse_error(path, error),
        // rav1d rejects bad bitstreams with an error code (research #15 §3.3).
        avif_decode::Error::Rav1d(code) => corrupt(format!("rav1d error ({code})")),
        avif_decode::Error::Yuv(error) => corrupt(error),
        avif_decode::Error::Unsupported(detail) if is_animation_message(detail) => {
            animation_error()
        }
        avif_decode::Error::Unsupported(detail) => ViewerError::Unsupported {
            format: Format::Avif,
            detail: detail.to_owned(),
        },
        avif_decode::Error::InternalError(detail) => ViewerError::internal(detail),
        other => ViewerError::internal(format!("unexpected AVIF decode error: {other}")),
    }
}

fn animation_error() -> ViewerError {
    ViewerError::Unsupported {
        format: Format::Avif,
        detail: ANIMATION_DETAIL.to_owned(),
    }
}

fn is_animation_message(detail: &str) -> bool {
    detail.contains("Animated AVIF") || detail.contains("animation")
}

/// Animation detection: the `avis` major/compatible brand, or a top-level
/// `moov` box (a sequence rather than a still `meta` + `mdat` file).
fn is_sequence(data: &[u8]) -> bool {
    ftyp_has_avis(data) || has_top_level_box(data, b"moov")
}

fn ftyp_has_avis(data: &[u8]) -> bool {
    if data.len() < 12 || &data[4..8] != b"ftyp" {
        return false;
    }
    if &data[8..12] == b"avis" {
        return true;
    }
    let box_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let end = box_size.min(data.len());
    let mut offset = 16; // major_brand + minor_version
    while offset + 4 <= end {
        if &data[offset..offset + 4] == b"avis" {
            return true;
        }
        offset += 4;
    }
    false
}

fn has_top_level_box(data: &[u8], name: &[u8; 4]) -> bool {
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let size = u32::from_be_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as u64;
        let box_type = &data[offset + 4..offset + 8];
        let (header_len, box_len) = match size {
            // Size 0 means "to end of file".
            0 => (8u64, (data.len() - offset) as u64),
            1 => {
                if offset + 16 > data.len() {
                    return false;
                }
                let large = u64::from_be_bytes([
                    data[offset + 8],
                    data[offset + 9],
                    data[offset + 10],
                    data[offset + 11],
                    data[offset + 12],
                    data[offset + 13],
                    data[offset + 14],
                    data[offset + 15],
                ]);
                (16, large)
            }
            other => (8, other),
        };
        if box_type == name {
            return true;
        }
        if box_len < header_len {
            return false;
        }
        let Some(next) = (offset as u64).checked_add(box_len) else {
            return false;
        };
        if next <= offset as u64 || next > data.len() as u64 {
            return false;
        }
        offset = next as usize;
    }
    false
}

fn to_rgba8(image: avif_decode::Image) -> Result<(Vec<u8>, Size), ViewerError> {
    let (width, height) = image_size(&image);
    let size = Size::new(width as u32, height as u32);
    // The announced-size gate already ran; this is belt-and-braces for a
    // container whose AV1 header disagrees with the decoded frame.
    check_size(size, Format::Avif)?;
    let (pixels, _, _) = match image {
        avif_decode::Image::Rgb8(img) => {
            expand(img.into_contiguous_buf(), |p| [p.r, p.g, p.b, 255])
        }
        avif_decode::Image::Rgb16(img) => expand(img.into_contiguous_buf(), |p| {
            [(p.r >> 8) as u8, (p.g >> 8) as u8, (p.b >> 8) as u8, 255]
        }),
        avif_decode::Image::Rgba8(img) => {
            expand(img.into_contiguous_buf(), |p| [p.r, p.g, p.b, p.a])
        }
        avif_decode::Image::Rgba16(img) => expand(img.into_contiguous_buf(), |p| {
            [
                (p.r >> 8) as u8,
                (p.g >> 8) as u8,
                (p.b >> 8) as u8,
                (p.a >> 8) as u8,
            ]
        }),
        avif_decode::Image::Gray8(img) => expand(img.into_contiguous_buf(), |p| {
            let g = p.value();
            [g, g, g, 255]
        }),
        avif_decode::Image::Gray16(img) => expand(img.into_contiguous_buf(), |p| {
            let g = (p.value() >> 8) as u8;
            [g, g, g, 255]
        }),
    };
    Ok((pixels, size))
}

fn image_size(image: &avif_decode::Image) -> (usize, usize) {
    match image {
        avif_decode::Image::Rgb8(img) => (img.width(), img.height()),
        avif_decode::Image::Rgb16(img) => (img.width(), img.height()),
        avif_decode::Image::Rgba8(img) => (img.width(), img.height()),
        avif_decode::Image::Rgba16(img) => (img.width(), img.height()),
        avif_decode::Image::Gray8(img) => (img.width(), img.height()),
        avif_decode::Image::Gray16(img) => (img.width(), img.height()),
    }
}

/// Normalise any `avif-decode` output to contiguous 8-bit RGBA.
///
/// 10/12-bit samples come back expanded to the full `u16` range (`luma16()` in
/// avif-decode), so the high byte is the 8-bit value.
fn expand<P, F>(image: (Vec<P>, usize, usize), convert: F) -> (Vec<u8>, usize, usize)
where
    F: Fn(P) -> [u8; 4],
{
    let (pixels, width, height) = image;
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for pixel in pixels {
        out.extend_from_slice(&convert(pixel));
    }
    (out, width, height)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::core::{DecodeQuality, Orientation, RenderRequest, Size, ViewerError};

    use super::*;

    fn scratch() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".worktrees/_scratch")
    }

    fn fixture(name: &str) -> Option<PathBuf> {
        let path = scratch().join("research-avif/fixtures").join(name);
        path.is_file().then_some(path)
    }

    fn full() -> RenderRequest {
        RenderRequest {
            max_dimension: None,
            quality: DecodeQuality::Full,
        }
    }

    /// `tiny.avif` ships with the avif-decode crate (registry or scratch).
    fn tiny_fixture() -> Option<PathBuf> {
        let scratch = scratch();
        let roots = [
            scratch.join("research-avif/crates"),
            scratch.join("cargo-home/registry/src"),
        ];
        for root in roots {
            if let Some(path) = find_crate_data(&root) {
                return Some(path);
            }
        }
        if let Some(home) = std::env::var_os("CARGO_HOME") {
            if let Some(path) = find_crate_data(&Path::new(&home).join("registry/src")) {
                return Some(path);
            }
        }
        None
    }

    fn find_crate_data(root: &Path) -> Option<PathBuf> {
        for entry in std::fs::read_dir(root).ok()?.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let crates = if name.starts_with("avif-decode-") {
                vec![path]
            } else {
                // `registry/src/<index>/avif-decode-*`
                std::fs::read_dir(&path)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with("avif-decode-"))
                    })
                    .collect()
            };
            for krate in crates {
                let tiny = krate.join("tests/data/tiny.avif");
                if tiny.is_file() {
                    return Some(tiny);
                }
            }
        }
        None
    }

    fn animated_fixture() -> Option<PathBuf> {
        let scratch = scratch();
        let fixtures = scratch.join("research-avif/fixtures");
        if let Ok(entries) = std::fs::read_dir(&fixtures) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("anim") && name.ends_with(".avif") {
                    return Some(entry.path());
                }
            }
        }
        let crates = scratch.join("research-avif/crates");
        for entry in std::fs::read_dir(&crates).ok()?.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("libavif-sys-") {
                continue;
            }
            let dir = entry
                .path()
                .join("libavif/android_jni/avifandroidjni/src/androidTest/assets/animated_avif");
            if let Ok(files) = std::fs::read_dir(&dir) {
                for file in files.flatten() {
                    let path = file.path();
                    if path.extension().is_some_and(|ext| ext == "avif") {
                        return Some(path);
                    }
                }
            }
        }
        None
    }

    fn open_fixture(path: &Path) -> Result<Box<dyn ImageSource>, ViewerError> {
        let metadata = super::super::read_metadata(path, Format::Avif);
        open(path, metadata)
    }

    fn check_24mp(name: &str) {
        let Some(path) = fixture(name) else {
            eprintln!("skip {name}: fixture absent");
            return;
        };
        let started = std::time::Instant::now();
        let mut source =
            open_fixture(&path).unwrap_or_else(|e| panic!("{name}: open failed: {e:?}"));
        let open_ms = started.elapsed().as_secs_f64() * 1000.0;
        {
            let meta = source.meta();
            assert_eq!(meta.format, Format::Avif);
            assert_eq!(meta.page, 0);
            assert_eq!(meta.frame_count, 1);
            assert!(meta.delays.is_empty());
            assert_eq!(meta.size, Size::new(6000, 4000));
            assert_eq!(meta.orientation, Orientation::Normal);
            assert!(meta.icc_profile.is_none());
            assert!(!meta.capabilities.editable);
            assert!(!meta.capabilities.scalable_render);
            assert!(!meta.capabilities.animation);
            assert!(!meta.capabilities.multi_page);
        }
        let started = std::time::Instant::now();
        let frame = source.frame(0, &full()).expect("frame 0");
        let frame_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(frame.size(), Size::new(6000, 4000));
        assert_eq!(frame.rgba8.len(), 6000 * 4000 * 4);
        assert!(
            frame.rgba8.iter().any(|&byte| byte != 0),
            "pixels are empty"
        );
        assert_eq!(frame.orientation, Orientation::Normal);
        assert!(frame.icc_profile.is_none());
        assert!(frame.delay.is_none());
        assert!(
            frame.rgba8.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
            "opaque source must keep alpha at 255"
        );
        println!("{name}: open (decode) {open_ms:.1} ms, frame(0) {frame_ms:.1} ms");
    }

    #[test]
    fn opens_24mp_8bit() {
        check_24mp("24mp-q60-8b.avif");
    }

    #[test]
    fn opens_24mp_10bit_downconverted() {
        check_24mp("24mp-q60.avif");
    }

    #[test]
    fn paris_exif_orientation_is_passed_through() {
        let Some(path) = fixture("paris_icc_exif_xmp.avif") else {
            eprintln!("skip paris fixture: absent");
            return;
        };
        let metadata = super::super::read_metadata(&path, Format::Avif);
        assert!(metadata.exif.is_some(), "paris carries EXIF");
        assert_eq!(
            metadata.orientation,
            Orientation::Normal,
            "paris fixture EXIF orientation is 1"
        );
        let mut source = open(&path, metadata).expect("paris opens");
        assert_eq!(source.meta().size, Size::new(403, 302));
        assert_eq!(source.meta().orientation, Orientation::Normal);
        assert!(source.meta().icc_profile.is_none(), "ICC is not read");
        let frame = source.frame(0, &full()).expect("frame 0");
        assert_eq!(frame.size(), Size::new(403, 302));
        assert_eq!(frame.orientation, Orientation::Normal);
        assert!(frame.icc_profile.is_none());
    }

    /// Rotate the fixture's EXIF orientation tag to 6 in a temp copy, then
    /// check the adapter passes it through without rotating the pixels.
    #[test]
    fn exif_orientation_rotates_display_only() {
        let Some(path) = fixture("paris_icc_exif_xmp.avif") else {
            eprintln!("skip paris fixture: absent");
            return;
        };
        let original = std::fs::read(&path).expect("read paris");
        let Some(patched) = patch_exif_orientation(&original, 6) else {
            eprintln!("skip EXIF patch: no orientation tag in fixture");
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let tmp = dir.path().join("rotated.avif");
        std::fs::write(&tmp, patched).expect("write patch");
        let metadata = super::super::read_metadata(&tmp, Format::Avif);
        assert_eq!(metadata.orientation, Orientation::Rotate90);
        let mut source = open(&tmp, metadata).expect("patched paris opens");
        assert_eq!(source.meta().orientation, Orientation::Rotate90);
        assert_eq!(
            source.meta().size,
            Size::new(403, 302),
            "meta.size stays pre-orientation"
        );
        let frame = source.frame(0, &full()).expect("frame 0");
        assert_eq!(frame.orientation, Orientation::Rotate90);
        assert_eq!(
            frame.size(),
            Size::new(403, 302),
            "decoder does not rotate pixels"
        );
    }

    /// `irot` is a known v1.1 limitation: 512×256 stays 512×256 even though
    /// the container declares a 90° rotation.
    #[test]
    fn irot_is_not_applied() {
        let Some(path) = fixture("abc_color_irot_alpha_irot.avif") else {
            eprintln!("skip irot fixture: absent");
            return;
        };
        let mut source = open_fixture(&path).expect("irot fixture opens");
        assert_eq!(source.meta().size, Size::new(512, 256));
        let frame = source.frame(0, &full()).expect("frame 0");
        assert_eq!(frame.size(), Size::new(512, 256));
        assert_eq!(frame.rgba8.len(), 512 * 256 * 4);
        assert!(
            frame.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] != 255),
            "alpha must be preserved"
        );
    }

    #[test]
    fn truncated_and_empty_are_corrupt() {
        for name in ["trunc-half.avif", "empty.avif"] {
            let Some(path) = fixture(name) else {
                eprintln!("skip {name}: fixture absent");
                continue;
            };
            match open_fixture(&path) {
                Err(ViewerError::Corrupt { .. }) => {}
                Err(other) => panic!("{name}: expected Corrupt, got {other:?}"),
                Ok(_) => panic!("{name}: expected an error, opened successfully"),
            }
        }
    }

    #[test]
    fn animated_is_unsupported() {
        let Some(path) = animated_fixture() else {
            eprintln!("skip animation fixture: absent");
            return;
        };
        match open_fixture(&path) {
            Err(ViewerError::Unsupported { format, detail }) => {
                assert_eq!(format, Format::Avif);
                assert_eq!(detail, "animation");
            }
            Err(other) => panic!("expected Unsupported animation, got {other:?}"),
            Ok(_) => panic!("animated AVIF opened successfully"),
        }
    }

    #[test]
    fn sequence_detection_covers_avis_and_moov() {
        // `avis` major brand, no `moov` needed.
        assert!(is_sequence(&[
            0, 0, 0, 12, b'f', b't', b'y', b'p', b'a', b'v', b'i', b's',
        ]));
        // `avis` in the compatible-brand list.
        assert!(is_sequence(&[
            0, 0, 0, 20, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f', 0, 0, 0, 0, b'a', b'v',
            b'i', b's',
        ]));
        // Still `avif` brand but a top-level sequence `moov` box.
        assert!(is_sequence(&[
            0, 0, 0, 16, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f', 0, 0, 0, 0, 0, 0, 0, 8,
            b'm', b'o', b'o', b'v',
        ]));
        assert!(!is_sequence(b"not an avif"));
    }

    #[test]
    fn tiny_opens_and_fast_equals_full() {
        let Some(path) = tiny_fixture() else {
            eprintln!("skip tiny.avif: crate source absent");
            return;
        };
        let mut source = open_fixture(&path).expect("tiny opens");
        assert_eq!(source.meta().size, Size::new(16, 16));
        assert_eq!(source.meta().frame_count, 1);
        let fast = source
            .frame(
                0,
                &RenderRequest {
                    max_dimension: Some(8),
                    quality: DecodeQuality::Fast,
                },
            )
            .expect("fast frame");
        assert_eq!(fast.size(), Size::new(16, 16), "Fast == Full");
        assert_eq!(fast.rgba8.len(), 16 * 16 * 4);
        // The cached frame was consumed above, so this decodes from disk.
        let full_frame = source.frame(0, &full()).expect("full frame");
        assert_eq!(fast.rgba8, full_frame.rgba8);
        let mut source = open_fixture(&path).expect("tiny opens again");
        assert!(matches!(
            source.frame(1, &full()),
            Err(ViewerError::Internal { .. })
        ));
    }

    /// Rewrite the IFD0 Orientation tag in a TIFF/EXIF blob inside the file.
    fn patch_exif_orientation(data: &[u8], value: u16) -> Option<Vec<u8>> {
        for (marker, little_endian) in [(b"II*\0".as_slice(), true), (b"MM\0*".as_slice(), false)] {
            let mut start = 0;
            while let Some(found) = find(&data[start..], marker) {
                let tiff = start + found;
                if let Some(offset) = write_orientation(data, tiff, little_endian, value) {
                    let mut patched = data.to_vec();
                    let bytes = if little_endian {
                        value.to_le_bytes()
                    } else {
                        value.to_be_bytes()
                    };
                    patched[offset..offset + 2].copy_from_slice(&bytes);
                    return Some(patched);
                }
                start = tiff + 4;
            }
        }
        None
    }

    fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn write_orientation(
        data: &[u8],
        tiff: usize,
        little_endian: bool,
        _value: u16,
    ) -> Option<usize> {
        let read_u16 = |offset: usize| -> Option<u16> {
            let bytes = data.get(offset..offset + 2)?;
            Some(if little_endian {
                u16::from_le_bytes([bytes[0], bytes[1]])
            } else {
                u16::from_be_bytes([bytes[0], bytes[1]])
            })
        };
        let read_u32 = |offset: usize| -> Option<u32> {
            let bytes = data.get(offset..offset + 4)?;
            Some(if little_endian {
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            } else {
                u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            })
        };
        let ifd = tiff + read_u32(tiff + 4)? as usize;
        let count = read_u16(ifd)? as usize;
        for entry in 0..count {
            let offset = ifd + 2 + entry * 12;
            let tag = read_u16(offset)?;
            let field_type = read_u16(offset + 2)?;
            let components = read_u32(offset + 4)?;
            if tag == 0x0112 && field_type == 3 && components == 1 {
                return Some(offset + 8);
            }
        }
        None
    }
}
