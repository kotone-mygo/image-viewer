//! JPEG XL (`jxl-oxide` 0.12.6): still images, first animation frame only.
//!
//! # Orientation
//!
//! `jxl-oxide` applies the orientation stored in the *image header* to
//! `Render::stream()`, and its `width()`/`height()` are already oriented
//! (spec §3.2 asks `Frame::rgba8` to stay in source orientation and leaves the
//! display rotation to the renderer). This decoder inverts the header
//! orientation with one scatter pass so the frame and [`SourceMeta`] report the
//! stored size, and reports the header orientation (EXIF orientation is used
//! only when the header is identity) so the engine applies it exactly once.
//!
//! # Concurrency and memory
//!
//! One shared 4-thread pool and one shared `AllocTracker` live in `OnceLock`s.
//! A process-wide decode lock serialises JXL work: spec §4.3 allows at most one
//! JXL thumbnail decode at a time, and the shared tracker then accounts for one
//! image at a time.
//!
//! # Panics
//!
//! 0.12.6 has known panics in the noise-synthesis and loading-frame paths
//! (research §6.2). `render_loading_frame` is never called, and every decode is
//! wrapped in `catch_unwind`; a panic becomes `Internal` (never escapes).

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use jxl_oxide::{
    AllocTracker, AuxBoxData, EnumColourEncoding, JxlImage, JxlThreadPool, RenderingIntent,
};

use crate::core::{
    Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, corrupt, frame as make_frame, io_error, meta as make_meta};

/// The one shared pool (spec §3.5). Never build a pool per render.
const JXL_THREADS: usize = 4;
/// `AllocTracker` ceiling; the tracker only covers jxl-grid allocations.
const JXL_ALLOC_LIMIT: usize = 1_200_000_000;

type JxlError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Shared `jxl-oxide` thread pool. `JxlThreadPool` clones cheaply (Arc inside);
/// the pool itself is created once per process.
fn thread_pool() -> JxlThreadPool {
    static POOL: OnceLock<JxlThreadPool> = OnceLock::new();
    POOL.get_or_init(|| JxlThreadPool::rayon(Some(JXL_THREADS)))
        .clone()
}

/// Shared allocation tracker. Serialised decodes mean the limit applies to the
/// image currently being decoded.
fn alloc_tracker() -> AllocTracker {
    static TRACKER: OnceLock<AllocTracker> = OnceLock::new();
    TRACKER
        .get_or_init(|| AllocTracker::with_limit(JXL_ALLOC_LIMIT))
        .clone()
}

/// Serialises all JXL decoding in this process (spec §4.3). A poisoned lock is
/// recovered: the panic itself is already caught below, so the mutex contents
/// (`()`) are always valid.
fn decode_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct JxlSource {
    path: PathBuf,
    meta: SourceMeta,
    metadata: SourceMetadata,
    frame: Option<Frame>,
    exif: Option<Arc<[u8]>>,
    warning: Option<&'static str>,
}

struct Decoded {
    meta: SourceMeta,
    frame: Frame,
    exif: Option<Arc<[u8]>>,
    warning: Option<&'static str>,
}

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let decoded = decode_serialized(path, &metadata)?;
    Ok(Box::new(JxlSource {
        path: path.to_path_buf(),
        meta: decoded.meta,
        metadata,
        frame: Some(decoded.frame),
        exif: decoded.exif,
        warning: decoded.warning,
    }))
}

impl ImageSource for JxlSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        // `Fast` equals `Full`; `max_dimension` is only a hint and jxl-oxide has
        // no scaled decode (spec §4.7).
        if index != 0 {
            return Err(ViewerError::internal(format!(
                "JPEG XL has no frame {index}"
            )));
        }
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        Ok(decode_serialized(&self.path, &self.metadata)?.frame)
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }

    fn warning(&self) -> Option<&'static str> {
        self.warning
    }
}

/// Acquire the process-wide decode lock and map a decoder panic to `Internal`.
fn decode_serialized(path: &Path, metadata: &SourceMetadata) -> Result<Decoded, ViewerError> {
    let _guard = decode_lock();
    match panic::catch_unwind(AssertUnwindSafe(|| decode(path, metadata))) {
        Ok(result) => result,
        Err(payload) => Err(ViewerError::internal(format!(
            "JPEG XL decoder panicked: {}",
            panic_message(&payload)
        ))),
    }
}

fn decode(path: &Path, metadata: &SourceMetadata) -> Result<Decoded, ViewerError> {
    let mut image = JxlImage::builder()
        .pool(thread_pool())
        .alloc_tracker(alloc_tracker())
        .open(path)
        .map_err(|error| map_error(path, error))?;

    // The header parse above does not allocate pixels; refuse >375 MP before
    // `render_frame` (spec §3.8, §3.7). `width()/height()` include the header
    // orientation, which does not change the area.
    check_size(Size::new(image.width(), image.height()), Format::Jxl)?;

    let header_orientation = Orientation::from_exif(
        u16::try_from(image.image_header().metadata.orientation).unwrap_or(1),
    );
    let (exif, aux_orientation) = read_exif(&image);
    // The image header is authoritative; EXIF orientation is only a fallback
    // when the header is identity (and matches what external tools show).
    let orientation = effective_orientation(
        header_orientation,
        aux_orientation.unwrap_or(metadata.orientation),
    );

    // CMYK needs a colour-management transform; v1.1 only saves ICC bytes and
    // never converts (spec §4.7).
    let icc = image.original_icc().map(<[u8]>::to_vec);
    if image.pixel_format().has_black() || is_cmyk_icc(icc.as_deref()) {
        return Err(ViewerError::Unsupported {
            format: Format::Jxl,
            detail: "CMYK JPEG XL".to_owned(),
        });
    }

    if icc.is_none() {
        // Enum colour spaces (Display P3, linear, …) are converted to sRGB by
        // jxl-oxide's own transform; no CMS is involved. An embedded ICC stays
        // untouched and is only saved as bytes (v1 policy).
        let encoding = if image.pixel_format().is_grayscale() {
            EnumColourEncoding::gray_srgb(RenderingIntent::Relative)
        } else {
            EnumColourEncoding::srgb(RenderingIntent::Relative)
        };
        image.request_color_encoding(encoding);
    }

    let associated_alpha = image
        .image_header()
        .metadata
        .ec_info
        .iter()
        .find(|ec| ec.is_alpha())
        .and_then(|ec| ec.alpha_associated())
        .unwrap_or(false);
    // v1.1 shows only the first keyframe; an animation is still viewable.
    let animated =
        image.image_header().metadata.animation.is_some() || image.num_loaded_keyframes() > 1;

    let render = image
        .render_frame(0)
        .map_err(|error| map_error(path, error))?;
    let (rgba8, size) = to_rgba(&render, header_orientation, associated_alpha)?;

    let frame = make_frame(size.w, size.h, rgba8, orientation, icc.clone(), None);
    let meta = make_meta(
        Format::Jxl,
        size,
        orientation,
        icc,
        1,
        Vec::new(),
        Capabilities::default(),
    );
    Ok(Decoded {
        meta,
        frame,
        exif,
        warning: animated.then_some("jxl_animation_first_frame"),
    })
}

/// Read the first EXIF aux box: raw TIFF block and orientation tag, if any.
fn read_exif(image: &JxlImage) -> (Option<Arc<[u8]>>, Option<Orientation>) {
    let Ok(AuxBoxData::Data(raw)) = image.aux_boxes().first_exif() else {
        return (None, None);
    };
    let payload = raw.payload();
    let offset = raw.tiff_header_offset() as usize;
    let Some(tiff) = payload.get(offset..) else {
        return (None, None);
    };
    let orientation = exif::Reader::new()
        .read_raw(tiff.to_vec())
        .ok()
        .and_then(|parsed| {
            parsed
                .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .and_then(|field| field.value.get_uint(0))
                .map(|value| Orientation::from_exif(value as u16))
        });
    (Some(Arc::from(tiff)), orientation)
}

fn is_cmyk_icc(icc: Option<&[u8]>) -> bool {
    // ICC header bytes 16..20 are the data colour space signature.
    icc.is_some_and(|profile| profile.get(16..20) == Some(b"CMYK".as_slice()))
}

/// Decode the oriented `stream()` into stored-orientation RGBA8.
///
/// `header_orientation` is the orientation jxl-oxide has already applied; the
/// scatter inverts it. One row is streamed at a time so a rotated image only
/// costs its output buffer, not a second full-size copy.
fn to_rgba(
    render: &jxl_oxide::Render,
    header_orientation: Orientation,
    associated_alpha: bool,
) -> Result<(Vec<u8>, Size), ViewerError> {
    let mut stream = render.stream();
    let oriented = Size::new(stream.width(), stream.height());
    if oriented.is_empty() {
        return Err(corrupt("JPEG XL frame has zero size"));
    }
    let stored = if header_orientation.swaps_axes() {
        Size::new(oriented.h, oriented.w)
    } else {
        oriented
    };
    let channels = stream.channels() as usize;
    if !(1..=4).contains(&channels) {
        return Err(ViewerError::Unsupported {
            format: Format::Jxl,
            detail: format!("{channels}-channel JPEG XL"),
        });
    }

    let out_len = stored.area() as usize * 4;
    let mut out = vec![0u8; out_len];

    // The common case (RGBA, no header rotation) writes the interleaved stream
    // straight into the frame buffer.
    if header_orientation == Orientation::Normal && channels == 4 {
        let written = stream.write_to_buffer(&mut out);
        if written != out.len() {
            return Err(corrupt("JPEG XL frame is truncated"));
        }
        if associated_alpha {
            unpremultiply_rgba(&mut out);
        }
        return Ok((out, stored));
    }

    let row_len = oriented.w as usize * channels;
    let mut row = vec![0u8; row_len];
    for y in 0..oriented.h {
        let written = stream.write_to_buffer(&mut row);
        if written != row.len() {
            return Err(corrupt("JPEG XL frame is truncated"));
        }
        if header_orientation == Orientation::Normal {
            let start = y as usize * oriented.w as usize * 4;
            let dst = &mut out[start..start + oriented.w as usize * 4];
            for (px, pixel) in row.chunks_exact(channels).zip(dst.as_chunks_mut::<4>().0) {
                pixel.copy_from_slice(&rgba_pixel(px, associated_alpha));
            }
        } else {
            for x in 0..oriented.w {
                let (sx, sy) = header_orientation.map_to_source(stored, i64::from(x), i64::from(y));
                let index = (sy as usize * stored.w as usize + sx as usize) * 4;
                let px = &row[x as usize * channels..(x as usize + 1) * channels];
                out[index..index + 4].copy_from_slice(&rgba_pixel(px, associated_alpha));
            }
        }
    }
    Ok((out, stored))
}

/// Gray / Gray+alpha / RGB / RGBA sample → straight-alpha RGBA8.
fn rgba_pixel(px: &[u8], associated_alpha: bool) -> [u8; 4] {
    let (mut r, mut g, mut b, a) = match px.len() {
        1 => (px[0], px[0], px[0], 255),
        2 => (px[0], px[0], px[0], px[1]),
        3 => (px[0], px[1], px[2], 255),
        _ => (px[0], px[1], px[2], px[3]),
    };
    if associated_alpha && (px.len() == 2 || px.len() == 4) && a != 255 {
        if a == 0 {
            r = 0;
            g = 0;
            b = 0;
        } else {
            r = unpremultiply(r, a);
            g = unpremultiply(g, a);
            b = unpremultiply(b, a);
        }
    }
    [r, g, b, a]
}

fn unpremultiply(value: u8, alpha: u8) -> u8 {
    let value = u32::from(value) * 255 + u32::from(alpha) / 2;
    (value / u32::from(alpha)).min(255) as u8
}

fn unpremultiply_rgba(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        if px[3] == 0 {
            px[..3].fill(0);
        } else if px[3] != 255 {
            px[0] = unpremultiply(px[0], px[3]);
            px[1] = unpremultiply(px[1], px[3]);
            px[2] = unpremultiply(px[2], px[3]);
        }
    }
}

fn map_error(path: &Path, error: JxlError) -> ViewerError {
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        // jxl-oxide surfaces a codestream that ends early as `UnexpectedEof`;
        // that is a truncated file, not an I/O failure (spec §3.6).
        if io.kind() == std::io::ErrorKind::UnexpectedEof {
            return corrupt(format!("truncated JPEG XL: {io}"));
        }
        return io_error(path, io);
    }
    let detail = error.to_string();
    if detail.contains("failed to allocate") {
        return ViewerError::ResourceLimit {
            limit: "decoder limits",
            actual: 0,
        };
    }
    corrupt(detail)
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "unknown panic".to_owned()
    }
}

/// Header orientation wins; EXIF is only consulted when the header is identity.
fn effective_orientation(header: Orientation, exif: Orientation) -> Orientation {
    if header == Orientation::Normal {
        exif
    } else {
        header
    }
}

#[allow(dead_code)]
fn _assert_send() {
    fn is_send<T: Send>() {}
    is_send::<JxlSource>();
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::*;

    fn fixture_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".worktrees/_scratch/research-jxl")
    }

    fn fixture(name: &str) -> Option<PathBuf> {
        let path = fixture_dir().join(name);
        path.is_file().then_some(path)
    }

    fn open_fixture(name: &str) -> Option<Box<dyn ImageSource>> {
        let path = fixture(name)?;
        match open(&path, SourceMetadata::default()) {
            Ok(source) => Some(source),
            Err(error) => panic!("{name} failed to open: {error:?}"),
        }
    }

    fn cmyk_fixture() -> Option<PathBuf> {
        std::fs::read_dir(fixture_dir())
            .ok()?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.to_ascii_lowercase().contains("cmyk"))
            })
    }

    #[test]
    fn gradient_8mp_decodes_and_reports_meta() {
        let Some(mut source) = open_fixture("gradient-8mp.jxl") else {
            return;
        };
        let meta = source.meta().clone();
        assert_eq!(meta.format, Format::Jxl);
        assert_eq!(meta.frame_count, 1);
        assert_eq!(meta.page, 0);
        assert!(meta.delays.is_empty());
        assert_eq!(meta.orientation, Orientation::Normal);
        assert_eq!(meta.size, Size::new(3266, 2449));
        assert!(!meta.capabilities.scalable_render);
        assert!(!meta.capabilities.animation);
        assert!(!meta.capabilities.multi_page);
        assert!(!meta.capabilities.editable);
        // The fixture encodes enum sRGB, so there is no source ICC to surface.
        assert!(meta.icc_profile.is_none());
        assert!(source.warning().is_none());

        let frame = source.frame(0, &RenderRequest::default()).expect("frame 0");
        assert_eq!(frame.size(), meta.size);
        assert_eq!(frame.orientation, meta.orientation);
        assert_eq!(frame.rgba8.len(), 3266 * 2449 * 4);
        assert!(
            frame.rgba8.as_chunks::<4>().0.iter().any(|px| px[3] != 0),
            "decoded pixels are empty"
        );
        assert!(frame.icc_profile.is_none());

        // Only frame 0 exists (v1.1 shows the first frame of an animation too).
        assert!(matches!(
            source.frame(1, &RenderRequest::default()),
            Err(ViewerError::Internal { .. })
        ));
    }

    #[test]
    fn oriented_6_reports_header_orientation_in_stored_orientation() {
        let Some(mut source) = open_fixture("oriented-6.jxl") else {
            return;
        };
        let meta = source.meta().clone();
        // The JXL image header says 6 (90° clockwise); the fixture's EXIF box
        // also carries 6. The header wins and the frame is stored 8x4 so the
        // engine rotates it once to 4x8.
        assert_eq!(meta.orientation, Orientation::Rotate90);
        assert_eq!(meta.size, Size::new(8, 4));
        assert_eq!(meta.orientation.apply_to_size(meta.size), Size::new(4, 8));

        let exif = source.raw_exif().expect("oriented fixture has EXIF");
        assert!(
            exif.starts_with(b"II*\0"),
            "raw EXIF starts with TIFF header"
        );
        let parsed = exif::Reader::new()
            .read_raw(exif.to_vec())
            .expect("EXIF parses");
        let tag = parsed
            .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
            .and_then(|field| field.value.get_uint(0));
        assert_eq!(tag, Some(6));

        let frame = source.frame(0, &RenderRequest::default()).expect("frame 0");
        assert_eq!(frame.size(), Size::new(8, 4));
        assert_eq!(frame.orientation, Orientation::Rotate90);
        assert_eq!(frame.rgba8.len(), 8 * 4 * 4);
        assert!(frame
            .rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[..3] != [0, 0, 0]));
    }

    #[test]
    fn oriented_6_stored_pixels_match_the_oriented_stream() {
        let Some(path) = fixture("oriented-6.jxl") else {
            return;
        };
        // Independent decode: the stream is already in display orientation.
        let image = JxlImage::builder()
            .pool(thread_pool())
            .open(&path)
            .expect("jxl open");
        let render = image.render_frame(0).expect("jxl render");
        let mut stream = render.stream();
        let (ow, oh, channels) = (stream.width(), stream.height(), stream.channels() as usize);
        assert_eq!((ow, oh, channels), (4, 8, 3));
        let mut oriented = vec![0u8; ow as usize * oh as usize * channels];
        assert_eq!(
            stream.write_to_buffer(&mut oriented),
            oriented.len(),
            "stream complete"
        );

        let Some(mut source) = open_fixture("oriented-6.jxl") else {
            return;
        };
        let frame = source.frame(0, &RenderRequest::default()).expect("frame 0");
        for y in 0..oh {
            for x in 0..ow {
                let (sx, sy) =
                    Orientation::Rotate90.map_to_source(frame.size(), i64::from(x), i64::from(y));
                let src =
                    &oriented[(y as usize * ow as usize + x as usize) * channels..][..channels];
                let dst =
                    &frame.rgba8[(sy as usize * frame.width as usize + sx as usize) * 4..][..4];
                assert_eq!(&dst[..3], src, "pixel ({x},{y})");
                assert_eq!(dst[3], 255, "opaque alpha ({x},{y})");
            }
        }
    }

    #[test]
    fn photo_24mp_decodes() {
        let Some(path) = fixture("photo-24mp.jxl") else {
            return;
        };
        // Compare against the encoder's own view of the header: this fixture
        // has no embedded ICC, but the assertion stays true if one is added.
        let expected_icc = {
            let image = JxlImage::builder()
                .pool(thread_pool())
                .open(&path)
                .expect("JXL header");
            image.original_icc().map(<[u8]>::to_vec)
        };
        let mut source = open(&path, SourceMetadata::default()).expect("open");
        let meta = source.meta().clone();
        assert_eq!(meta.size, Size::new(6000, 4000));
        assert_eq!(meta.orientation, Orientation::Normal);
        assert_eq!(meta.icc_profile, expected_icc);
        let frame = source.frame(0, &RenderRequest::default()).expect("frame 0");
        assert_eq!(frame.size(), Size::new(6000, 4000));
        assert_eq!(frame.icc_profile.as_deref(), meta.icc_profile.as_deref());
        assert_eq!(frame.rgba8.len(), 6000 * 4000 * 4);
        assert!(frame.rgba8.iter().any(|&byte| byte != 0));
    }

    #[test]
    fn animation_decodes_the_first_frame_and_warns() {
        // Optional scratch fixture (`cjxl anim.gif anim.jxl`); skipped when absent.
        let Some(mut source) = open_fixture("anim.jxl") else {
            return;
        };
        let meta = source.meta().clone();
        assert_eq!(meta.frame_count, 1);
        assert!(meta.delays.is_empty());
        assert!(!meta.capabilities.animation);
        assert!(!meta.capabilities.multi_page);
        assert_eq!(source.warning(), Some("jxl_animation_first_frame"));
        let frame = source.frame(0, &RenderRequest::default()).expect("frame 0");
        assert_eq!(frame.size(), Size::new(2, 2));
        assert_eq!(frame.rgba8.len(), 2 * 2 * 4);
    }

    #[test]
    fn malformed_inputs_are_errors_not_panics() {
        for name in ["future.jxl", "fuzz-523.jxl"] {
            let Some(path) = fixture(name) else {
                continue;
            };
            let result = panic::catch_unwind(|| open(&path, SourceMetadata::default()));
            let error = match result {
                Ok(Ok(_)) => panic!("{name} unexpectedly decoded"),
                Ok(Err(error)) => error,
                Err(_) => panic!("{name} escaped catch_unwind"),
            };
            assert!(
                matches!(
                    error,
                    ViewerError::Corrupt { .. } | ViewerError::Internal { .. }
                ),
                "{name}: {error:?}"
            );
        }
    }

    #[test]
    fn missing_file_maps_to_io() {
        let error = match open(
            Path::new("/nonexistent/image-viewer-jxl-test.jxl"),
            SourceMetadata::default(),
        ) {
            Ok(_) => panic!("missing file opened"),
            Err(error) => error,
        };
        assert!(matches!(error, ViewerError::Io { .. }), "{error:?}");
    }

    #[test]
    fn cmyk_fixture_is_unsupported() {
        let Some(path) = cmyk_fixture() else {
            return; // No CMYK fixture in scratch; research §11 records this.
        };
        let error = match open(&path, SourceMetadata::default()) {
            Ok(_) => panic!("CMYK JPEG XL opened"),
            Err(error) => error,
        };
        assert!(
            matches!(
                error,
                ViewerError::Unsupported {
                    format: Format::Jxl,
                    ..
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    fn header_orientation_beats_exif_fallback() {
        assert_eq!(
            effective_orientation(Orientation::Rotate90, Orientation::FlipH),
            Orientation::Rotate90
        );
        assert_eq!(
            effective_orientation(Orientation::Normal, Orientation::Rotate90),
            Orientation::Rotate90
        );
        assert_eq!(
            effective_orientation(Orientation::Normal, Orientation::Normal),
            Orientation::Normal
        );
        assert_eq!(
            effective_orientation(Orientation::Transverse, Orientation::Normal),
            Orientation::Transverse
        );
    }

    #[test]
    fn stored_orientation_is_the_inverse_grid() {
        let stored = Size::new(3, 2);
        for orientation in [
            Orientation::FlipH,
            Orientation::Rotate180,
            Orientation::FlipV,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ] {
            let oriented = orientation.apply_to_size(stored);
            let mut seen = HashSet::new();
            for y in 0..oriented.h {
                for x in 0..oriented.w {
                    let (sx, sy) = orientation.map_to_source(stored, i64::from(x), i64::from(y));
                    assert!((0..i64::from(stored.w)).contains(&sx));
                    assert!((0..i64::from(stored.h)).contains(&sy));
                    assert!(seen.insert((sx, sy)), "{orientation:?} is a bijection");
                }
            }
            assert_eq!(seen.len(), stored.area() as usize);
        }
    }

    #[test]
    fn channel_expansion_and_associated_alpha() {
        assert_eq!(rgba_pixel(&[10], false), [10, 10, 10, 255]);
        assert_eq!(rgba_pixel(&[10, 128], false), [10, 10, 10, 128]);
        assert_eq!(rgba_pixel(&[10, 20, 30], false), [10, 20, 30, 255]);
        assert_eq!(rgba_pixel(&[10, 20, 30, 40], false), [10, 20, 30, 40]);
        // Associated (premultiplied) alpha 128 with value 64 is 50% coverage.
        assert_eq!(rgba_pixel(&[64, 64, 64, 128], true), [128, 128, 128, 128]);
        assert_eq!(rgba_pixel(&[64, 64, 64, 0], true), [0, 0, 0, 0]);
        assert_eq!(rgba_pixel(&[64, 64, 64, 255], true), [64, 64, 64, 255]);
    }
}
