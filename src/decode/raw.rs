//! RAW embedded preview (`rawler` 0.8.0) — preview only, never develop.
//!
//! v1.1 supports the nine RAW families whose 0.8.0 decoder implements
//! `preview_image` (ARW / CR2 / CR3·CRM / DNG / NEF / PEF / RAF / RW2·RWL /
//! TFR). Everything else — including ORF / SRW — has no preview path in this
//! release and is reported as `Unsupported`; we never call `full_image`,
//! `raw_image` or the `analyze::extract_preview_pixels` helper because those
//! fall back to a full develop (spec §3.6, §4.7).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use image::DynamicImage;
use rawler::decoders::RawDecodeParams;
use rawler::rawsource::RawSource;
use rawler::RawlerError;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, corrupt, frame, io_error, meta};

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let preview = read_preview(path, metadata.orientation)?;
    let meta = meta(
        Format::Raw,
        preview.size,
        preview.orientation,
        None,
        1,
        Vec::new(),
        Capabilities::default(),
    );
    let frame = frame(
        preview.size.w,
        preview.size.h,
        preview.rgba8,
        preview.orientation,
        None,
        None,
    );
    Ok(Box::new(RawPreviewSource {
        path: path.to_path_buf(),
        meta,
        frame: Some(frame),
    }))
}

struct RawPreviewSource {
    path: PathBuf,
    meta: SourceMeta,
    frame: Option<Frame>,
}

impl ImageSource for RawPreviewSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(ViewerError::internal(format!(
                "RAW preview has a single frame, requested {index}"
            )));
        }
        // `Fast` and `Full` are the same here: the embedded preview is the only
        // pixel data this source can produce (v1.1 §4.2).
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        let preview = read_preview(&self.path, self.meta.orientation)?;
        if preview.size != self.meta.size {
            return Err(corrupt(format!(
                "RAW preview size changed from {}x{} to {}x{}",
                self.meta.size.w, self.meta.size.h, preview.size.w, preview.size.h
            )));
        }
        Ok(frame(
            preview.size.w,
            preview.size.h,
            preview.rgba8,
            self.meta.orientation,
            None,
            None,
        ))
    }
}

struct Preview {
    rgba8: Vec<u8>,
    size: Size,
    orientation: Orientation,
}

/// Decode the embedded preview once. `SourceMeta.size` is the preview size,
/// so opening and the first frame share this one decode (research §8.3).
///
/// `fallback_orientation` is the EXIF value from `read_metadata`; the RAW's
/// own `raw_metadata` wins when it carries one. ICC is deliberately never read.
fn read_preview(path: &Path, fallback_orientation: Orientation) -> Result<Preview, ViewerError> {
    let path = path.to_path_buf();
    // rawler 0.8 documents that it is not suitable for untrusted input and its
    // preview path has known `unimplemented!()` panics (research §3.4).
    match catch_unwind(AssertUnwindSafe(move || {
        decode_preview(&path, fallback_orientation)
    })) {
        Ok(result) => result,
        Err(payload) => Err(panic_error(payload)),
    }
}

fn decode_preview(path: &Path, fallback: Orientation) -> Result<Preview, ViewerError> {
    // `RawSource` is rawler 0.8's byte-sniffing source (mmap). The format is
    // decided by the bytes, never by the file extension.
    let source = RawSource::new(path).map_err(|error| io_error(path, &error))?;
    let params = RawDecodeParams::default();
    let decoder = rawler::get_decoder(&source).map_err(map_rawler_error)?;
    let hint = format!("{:?}", decoder.format_hint());
    // EXIF orientation comes from the RAW's own IFD; `read_metadata` may have
    // parsed the same tag already, so it is a fallback, not a default guess.
    let orientation = decoder
        .raw_metadata(&source, &params)
        .ok()
        .and_then(|metadata| metadata.exif.orientation)
        .map(Orientation::from_exif)
        .unwrap_or(fallback);
    let preview = decoder
        .preview_image(&source, &params)
        .map_err(map_rawler_error)?
        .ok_or_else(|| missing_preview(&hint))?;
    let size = Size::new(preview.width(), preview.height());
    let rgba8 = preview_to_rgba8(preview)?;
    Ok(Preview {
        rgba8,
        size,
        orientation,
    })
}

fn missing_preview(hint: &str) -> ViewerError {
    let family = if hint == "Unknown" { "this RAW" } else { hint };
    ViewerError::Unsupported {
        format: Format::Raw,
        detail: format!(
            "no embedded preview available for {family} (rawler 0.8.0 preview-only; develop disabled)"
        ),
    }
}

fn map_rawler_error(error: RawlerError) -> ViewerError {
    match error {
        RawlerError::Unsupported {
            what,
            model,
            make,
            mode,
        } => {
            let mut detail = what;
            if !make.is_empty() || !model.is_empty() {
                detail = format!("{detail} ({make} {model})");
            }
            if !mode.is_empty() {
                detail = format!("{detail} [mode {mode}]");
            }
            ViewerError::Unsupported {
                format: Format::Raw,
                detail,
            }
        }
        RawlerError::DecoderFailed(detail) => corrupt(detail),
    }
}

fn panic_error(payload: Box<dyn std::any::Any + Send>) -> ViewerError {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic payload".to_owned());
    ViewerError::internal(format!("rawler preview decode panicked: {detail}"))
}

/// Convert rawler's preview to 8-bit RGBA in source orientation.
///
/// JPEG previews arrive as 8-bit RGB; DNG previews may be 16-bit (or float).
/// 16-bit samples are rounded exactly like `image`'s `to_rgba8`: `(v + 128) /
/// 257`. Pixels with 1 or 3 channels get an opaque alpha.
fn preview_to_rgba8(preview: DynamicImage) -> Result<Vec<u8>, ViewerError> {
    use DynamicImage::*;

    let width = preview.width();
    let height = preview.height();
    // The preview is already decoded by rawler at this point; this gates our
    // own RGBA8 allocation and keeps the 375 MP policy (spec §3.8).
    check_size(Size::new(width, height), Format::Raw)?;
    let width = width as usize;
    let height = height as usize;
    let rgba8 = match preview {
        ImageLuma8(buffer) => rgba8_from_u8(buffer.as_raw(), width, height, 1, width)?,
        ImageLumaA8(buffer) => rgba8_from_u8(buffer.as_raw(), width, height, 2, width * 2)?,
        ImageRgb8(buffer) => rgba8_from_u8(buffer.as_raw(), width, height, 3, width * 3)?,
        ImageRgba8(buffer) => buffer.into_raw(),
        ImageLuma16(buffer) => rgba8_from_u16(buffer.as_raw(), width, height, 1, width)?,
        ImageLumaA16(buffer) => rgba8_from_u16(buffer.as_raw(), width, height, 2, width * 2)?,
        ImageRgb16(buffer) => rgba8_from_u16(buffer.as_raw(), width, height, 3, width * 3)?,
        ImageRgba16(buffer) => rgba8_from_u16(buffer.as_raw(), width, height, 4, width * 4)?,
        // Float previews are suspicious data (rawler itself says "may not
        // work"); let `image` clamp them and apply the same length check.
        other => other.to_rgba8().into_raw(),
    };
    check_rgba8_len(&rgba8, width, height)?;
    Ok(rgba8)
}

fn rgba8_from_u8(
    samples: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    row_stride: usize,
) -> Result<Vec<u8>, ViewerError> {
    let pixels = validate_rows(samples.len(), width, height, channels, row_stride)?;
    let mut out = Vec::with_capacity(pixels * 4);
    for row in (0..height).map(|y| &samples[y * row_stride..y * row_stride + width * channels]) {
        for pixel in row.chunks_exact(channels) {
            out.extend_from_slice(&rgba8_pixel(pixel, 255));
        }
    }
    Ok(out)
}

fn rgba8_from_u16(
    samples: &[u16],
    width: usize,
    height: usize,
    channels: usize,
    row_stride: usize,
) -> Result<Vec<u8>, ViewerError> {
    let pixels = validate_rows(samples.len(), width, height, channels, row_stride)?;
    let mut out = Vec::with_capacity(pixels * 4);
    for row in (0..height).map(|y| &samples[y * row_stride..y * row_stride + width * channels]) {
        for pixel in row.chunks_exact(channels) {
            let first = u16_to_u8(pixel[0]);
            let (r, g, b, a) = match channels {
                1 => (first, first, first, 255),
                2 => (first, first, first, u16_to_u8(pixel[1])),
                3 => (first, u16_to_u8(pixel[1]), u16_to_u8(pixel[2]), 255),
                4 => (
                    first,
                    u16_to_u8(pixel[1]),
                    u16_to_u8(pixel[2]),
                    u16_to_u8(pixel[3]),
                ),
                _ => unreachable!("channel count was validated"),
            };
            out.extend_from_slice(&[r, g, b, a]);
        }
    }
    Ok(out)
}

/// Layout of one RGBA8 pixel from a 1/2/3/4-channel 8-bit sample.
fn rgba8_pixel(pixel: &[u8], opaque_alpha: u8) -> [u8; 4] {
    match pixel {
        [gray] => [*gray, *gray, *gray, opaque_alpha],
        [gray, alpha] => [*gray, *gray, *gray, *alpha],
        [r, g, b] => [*r, *g, *b, opaque_alpha],
        [r, g, b, alpha] => [*r, *g, *b, *alpha],
        _ => unreachable!("channel count was validated"),
    }
}

fn u16_to_u8(value: u16) -> u8 {
    ((u32::from(value) + 128) / 257) as u8
}

fn validate_rows(
    len: usize,
    width: usize,
    height: usize,
    channels: usize,
    row_stride: usize,
) -> Result<usize, ViewerError> {
    if width == 0 || height == 0 || !(1..=4).contains(&channels) {
        return Err(corrupt("RAW preview has an unsupported pixel layout"));
    }
    let row_samples = width
        .checked_mul(channels)
        .ok_or_else(|| corrupt("RAW preview dimensions overflow"))?;
    if row_stride < row_samples {
        return Err(corrupt("RAW preview row stride is too small"));
    }
    let needed = (height - 1)
        .checked_mul(row_stride)
        .and_then(|offset| offset.checked_add(row_samples))
        .ok_or_else(|| corrupt("RAW preview dimensions overflow"))?;
    if len < needed {
        return Err(corrupt("RAW preview pixel buffer is truncated"));
    }
    let pixels = width
        .checked_mul(height)
        .ok_or_else(|| corrupt("RAW preview dimensions overflow"))?;
    pixels
        .checked_mul(4)
        .ok_or_else(|| corrupt("RAW preview dimensions overflow"))?;
    Ok(pixels)
}

fn check_rgba8_len(rgba8: &[u8], width: usize, height: usize) -> Result<(), ViewerError> {
    let expected = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| corrupt("RAW preview dimensions overflow"))?;
    if rgba8.len() != expected {
        return Err(corrupt(format!(
            "RAW preview produced {} bytes, expected {expected}",
            rgba8.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Luma, LumaA, Rgb, Rgba};

    fn write_temp(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write fixture");
        (dir, path)
    }

    #[test]
    fn text_file_is_rejected_without_panicking() {
        let (_dir, path) = write_temp("not-a-raw.dng", b"404: Not Found\n");
        match open(&path, SourceMetadata::default()) {
            Err(ViewerError::Unsupported { format, .. }) => assert_eq!(format, Format::Raw),
            Err(ViewerError::Corrupt { .. }) => {}
            Ok(_) => panic!("a text file must not open as a RAW preview"),
            Err(error) => panic!("unexpected error for text file: {error:?}"),
        }
    }

    #[test]
    fn fourteen_byte_research_fakes_are_rejected_without_panicking() {
        // `.worktrees/_scratch` holds four 14-byte files that are literally
        // "404: Not Found". rawler finds no container and returns
        // `Unsupported { what: "No decoder found" }`, which we surface as
        // `Unsupported { format: Raw, .. }`.
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(".worktrees/_scratch/research-raw/fixtures");
        for name in [
            "10bit.dng",
            "12bit.dng",
            "8bit_lintable.dng",
            "uncompressed_multistrip_16row.dng",
        ] {
            let path = dir.join(name);
            if !path.exists() {
                eprintln!("skip: {} is absent", path.display());
                continue;
            }
            let error = open(&path, SourceMetadata::default())
                .err()
                .unwrap_or_else(|| panic!("{} unexpectedly opened", path.display()));
            eprintln!("{} -> {error:?}", path.display());
            // These text files are not a container at all, so rawler stops at
            // `get_decoder` with `what: "No decoder found"`.
            match &error {
                ViewerError::Unsupported {
                    format: Format::Raw,
                    detail,
                } => assert_eq!(
                    detail,
                    "No decoder found",
                    "{} produced an unexpected detail",
                    path.display()
                ),
                other => panic!("{} produced {other:?}", path.display()),
            }
        }
    }

    #[test]
    fn real_raw_preview_is_opened_when_one_exists() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(".worktrees/_scratch");
        let candidates = find_raw_candidates(&root);
        if candidates.is_empty() {
            eprintln!("skip: no RAW-sized candidate under {}", root.display());
            return;
        }
        for path in candidates {
            match open(&path, SourceMetadata::default()) {
                Ok(mut source) => {
                    let meta = source.meta().clone();
                    assert_eq!(meta.format, Format::Raw);
                    assert_eq!(meta.page, 0);
                    assert_eq!(meta.frame_count, 1);
                    assert!(meta.delays.is_empty());
                    assert!(meta.icc_profile.is_none());
                    assert!(!meta.capabilities.editable);
                    assert!(!meta.capabilities.animation);
                    assert!(!meta.capabilities.multi_page);
                    assert!(!meta.capabilities.scalable_render);
                    let frame = source
                        .frame(0, &RenderRequest::default())
                        .expect("cached preview frame");
                    assert_eq!(frame.size(), meta.size);
                    assert_eq!(frame.orientation, meta.orientation);
                    assert!(frame.icc_profile.is_none());
                    assert_eq!(
                        frame.rgba8.len(),
                        meta.size.area() as usize * 4,
                        "{}",
                        path.display()
                    );
                    assert!(
                        matches!(
                            source.frame(1, &RenderRequest::default()),
                            Err(ViewerError::Internal { .. })
                        ),
                        "only frame 0 exists"
                    );
                    eprintln!("verified real RAW preview: {}", path.display());
                    return;
                }
                // A fake/unsupported/ORF candidate: not a preview fixture.
                Err(ViewerError::Unsupported { .. } | ViewerError::Corrupt { .. }) => {
                    eprintln!("skip: {} is not a preview-bearing RAW", path.display());
                }
                Err(error) => panic!("unexpected error for {}: {error:?}", path.display()),
            }
        }
        eprintln!("skip: no preview-bearing RAW under {}", root.display());
    }

    fn find_raw_candidates(root: &Path) -> Vec<PathBuf> {
        fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
            if depth > 4 || out.len() >= 8 {
                return;
            }
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if file_type.is_dir() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    // Skip build/cache trees; only user fixtures are relevant.
                    if name.starts_with("target")
                        || matches!(
                            name.as_ref(),
                            "cargo-home" | "cache" | "state" | "fakehome" | ".git"
                        )
                    {
                        continue;
                    }
                    walk(&path, depth + 1, out);
                } else if file_type.is_file() && is_raw_extension(&path) {
                    let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                    if size >= 1_000_000 {
                        out.push(path);
                    }
                }
            }
        }

        let mut out = Vec::new();
        walk(root, 0, &mut out);
        out
    }

    fn is_raw_extension(path: &Path) -> bool {
        const RAW_EXTENSIONS: &[&str] = &[
            "3fr", "arw", "cr2", "cr3", "crm", "crw", "dcr", "dcs", "dng", "erf", "fff", "iiq",
            "kdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl",
            "srw", "tfr", "x3f",
        ];
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                RAW_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
            })
    }

    #[test]
    fn converts_u8_rgb_rows_to_rgba8() {
        let samples = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let rgba8 = rgba8_from_u8(&samples, 2, 2, 3, 6).unwrap();
        assert_eq!(
            rgba8,
            vec![
                1, 2, 3, 255, 4, 5, 6, 255, // row 0
                7, 8, 9, 255, 10, 11, 12, 255, // row 1
            ]
        );
    }

    #[test]
    fn honours_row_stride_padding() {
        // Two RGB pixels per row with two padding bytes after each row.
        let samples = [
            1, 2, 3, 4, 5, 6, 0xEE, 0xEE, 7, 8, 9, 10, 11, 12, 0xEE, 0xEE,
        ];
        let rgba8 = rgba8_from_u8(&samples, 2, 2, 3, 8).unwrap();
        assert_eq!(
            rgba8,
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255,]
        );
    }

    #[test]
    fn converts_u16_rows_with_rounding_and_opaque_alpha() {
        // 0 -> 0, 0x8080 -> 128, 65535 -> 255, 257 -> 1.
        let samples = [0u16, 0x8080, 65535, 65535, 0, 257];
        let rgba8 = rgba8_from_u16(&samples, 2, 1, 3, 6).unwrap();
        assert_eq!(rgba8, vec![0, 128, 255, 255, 255, 0, 1, 255]);
    }

    #[test]
    fn expands_luma_and_preserves_explicit_alpha() {
        assert_eq!(
            rgba8_from_u8(&[10, 20], 2, 1, 1, 2).unwrap(),
            vec![10, 10, 10, 255, 20, 20, 20, 255]
        );
        assert_eq!(
            rgba8_from_u8(&[10, 7], 1, 1, 2, 2).unwrap(),
            vec![10, 10, 10, 7]
        );
        assert_eq!(
            rgba8_from_u8(&[1, 2, 3, 4], 1, 1, 4, 4).unwrap(),
            vec![1, 2, 3, 4]
        );
        assert_eq!(
            rgba8_from_u16(&[0x8080, 0x0101], 1, 1, 2, 2).unwrap(),
            vec![128, 128, 128, 1]
        );
    }

    #[test]
    fn rejects_truncated_or_misshapen_buffers() {
        assert!(matches!(
            rgba8_from_u8(&[1, 2], 2, 1, 3, 6),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            rgba8_from_u8(&[1, 2, 3], 1, 1, 3, 2),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            rgba8_from_u8(&[], 0, 1, 3, 0),
            Err(ViewerError::Corrupt { .. })
        ));
        assert!(matches!(
            rgba8_from_u16(&[0], 2, 1, 3, 6),
            Err(ViewerError::Corrupt { .. })
        ));
    }

    #[test]
    fn converts_dynamic_image_previews() {
        let rgb8: image::RgbImage = ImageBuffer::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6]).unwrap();
        let rgba8 = preview_to_rgba8(DynamicImage::ImageRgb8(rgb8)).unwrap();
        assert_eq!(rgba8, vec![1, 2, 3, 255, 4, 5, 6, 255]);

        let rgb16: ImageBuffer<Rgb<u16>, Vec<u16>> =
            ImageBuffer::from_raw(2, 1, vec![0, 0x8080, 65535, 65535, 0, 257]).unwrap();
        let rgba8 = preview_to_rgba8(DynamicImage::ImageRgb16(rgb16)).unwrap();
        assert_eq!(rgba8, vec![0, 128, 255, 255, 255, 0, 1, 255]);

        let luma8: ImageBuffer<Luma<u8>, Vec<u8>> =
            ImageBuffer::from_raw(1, 2, vec![1, 2]).unwrap();
        let rgba8 = preview_to_rgba8(DynamicImage::ImageLuma8(luma8)).unwrap();
        assert_eq!(rgba8, vec![1, 1, 1, 255, 2, 2, 2, 255]);

        let luma_a8: ImageBuffer<LumaA<u8>, Vec<u8>> =
            ImageBuffer::from_raw(1, 1, vec![9, 4]).unwrap();
        let rgba8 = preview_to_rgba8(DynamicImage::ImageLumaA8(luma_a8)).unwrap();
        assert_eq!(rgba8, vec![9, 9, 9, 4]);

        let rgba8_image: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_raw(1, 1, vec![1, 2, 3, 4]).unwrap();
        let rgba8 = preview_to_rgba8(DynamicImage::ImageRgba8(rgba8_image)).unwrap();
        assert_eq!(rgba8, vec![1, 2, 3, 4]);
    }

    #[test]
    fn maps_rawler_errors() {
        let unsupported = map_rawler_error(RawlerError::Unsupported {
            what: "Unknown camera".to_owned(),
            model: "MODEL".to_owned(),
            make: "MAKE".to_owned(),
            mode: "".to_owned(),
        });
        match unsupported {
            ViewerError::Unsupported { format, detail } => {
                assert_eq!(format, Format::Raw);
                assert!(detail.contains("Unknown camera"));
                assert!(detail.contains("MAKE MODEL"));
            }
            other => panic!("expected Unsupported, got {other:?}"),
        }
        assert!(matches!(
            map_rawler_error(RawlerError::DecoderFailed("bad preview".to_owned())),
            ViewerError::Corrupt { .. }
        ));
        assert!(matches!(
            missing_preview("ORF"),
            ViewerError::Unsupported {
                format: Format::Raw,
                ..
            }
        ));
    }
}
