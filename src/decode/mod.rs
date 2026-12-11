//! Decoder registry, probe and metadata (spec §4.2, v1.1 §4.2).

#[cfg(feature = "avif")]
mod avif;
mod cancel;
mod gif;
mod image_static;
mod jpeg;
mod jxl;
mod magic;
mod metadata;
mod pdf;
mod png;
#[cfg(feature = "psd")]
mod psd;
#[cfg(feature = "raw")]
mod raw;
mod subprocess;
mod svg;
mod tiff;
mod webp;

use std::path::Path;

use crate::core::{Format, Frame, ImageSource, Orientation, Size, ViewerError};

pub use cancel::{bump as bump_cancel, generation as cancel_generation};
pub use magic::{magic_format, magic_matches};
pub use metadata::{normalize_exif, read_metadata, SourceMetadata};
pub use subprocess::tool_available;

/// Hard decoded-pixel ceiling: >375 MP is refused before allocating (spec §3.8).
pub const MAX_PIXELS: u64 = 375_000_000;

/// Open the right ImageSource for a path, probing format + metadata.
pub fn open_source(path: &Path) -> Result<(Box<dyn ImageSource>, SourceMetadata), ViewerError> {
    let format = probe_format(path)?;
    let metadata = read_metadata(path, format);
    let source: Box<dyn ImageSource> = match format {
        Format::Jpeg => Box::new(jpeg::JpegSource::open(path, metadata.clone())?),
        Format::Png => png::open(path, metadata.clone())?,
        Format::Gif => Box::new(gif::GifSource::open(path, metadata.clone())?),
        Format::WebP => webp::open(path, metadata.clone())?,
        Format::Bmp | Format::Ico | Format::Qoi => {
            image_static::open(path, format, metadata.clone())?
        }
        Format::Tiff => tiff::open(path, metadata.clone())?,
        Format::Jxl => jxl::open(path, metadata.clone())?,
        Format::Svg => svg::open(path, metadata.clone())?,
        Format::Pdf => {
            if !pdf::available() {
                return Err(ViewerError::unavailable_dependency("poppler-utils"));
            }
            pdf::open(path, metadata.clone())?
        }
        #[cfg(feature = "avif")]
        Format::Avif => avif::open(path, metadata.clone())?,
        #[cfg(feature = "psd")]
        Format::Psd => psd::open(path, metadata.clone())?,
        #[cfg(feature = "raw")]
        Format::Raw => raw::open(path, metadata.clone())?,
        #[cfg(not(feature = "avif"))]
        Format::Avif => {
            return Err(ViewerError::unavailable_build(Format::Avif, "feature:avif"));
        }
        #[cfg(not(feature = "psd"))]
        Format::Psd => {
            return Err(ViewerError::unavailable_build(Format::Psd, "feature:psd"));
        }
        #[cfg(not(feature = "raw"))]
        Format::Raw => {
            return Err(ViewerError::unavailable_build(Format::Raw, "feature:raw"));
        }
        Format::Heic | Format::Video => {
            return Err(ViewerError::Unavailable {
                component: format.display_name(),
                hint: "v2",
            });
        }
        Format::Unknown => {
            return Err(ViewerError::corrupt("無法辨識檔案格式"));
        }
    };
    Ok((source, metadata))
}

/// Determine the effective format from the filename and magic bytes.
pub fn probe_format(path: &Path) -> Result<Format, ViewerError> {
    let ext = Format::from_path(path);
    let magic = read_head(path)
        .ok()
        .and_then(|head| magic::magic_format(&head));
    match (ext, magic) {
        // RAW is probed by `rawler` at open time, not by magic bytes (§5.3).
        (Some(Format::Raw), _) => Ok(Format::Raw),
        // HEIF containers share an ftyp brand; the extension picks HEIC.
        (Some(Format::Heic), Some(Format::Avif)) => Ok(Format::Heic),
        // An AVIF with a `mif1` major brand still sniffs as HEIC; the
        // extension keeps it AVIF (spec §5.3).
        (Some(Format::Avif), Some(Format::Heic)) => Ok(Format::Avif),
        // SVG's loose (and gzip) magic only counts when the extension says SVG;
        // an anonymous `.gz` is not an image (§5.3).
        (_, Some(Format::Svg)) if ext != Some(Format::Svg) => match ext {
            Some(known) if known != Format::Unknown => Ok(known),
            _ => Err(ViewerError::corrupt("無法辨識檔案格式")),
        },
        // Magic wins for v1 formats: a mislabelled file still opens.
        (_, Some(m)) if m.is_v1() => Ok(m),
        // A known future magic beats a wrong or missing extension.
        (_, Some(m)) if m != Format::Unknown => Ok(m),
        (Some(e), _) if e != Format::Unknown => Ok(e),
        _ => Err(ViewerError::Corrupt {
            detail: "無法辨識檔案格式".to_owned(),
        }),
    }
}

/// Read a small prefix for magic sniffing.
pub fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 512];
    let n = file.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

pub(crate) fn check_size(size: Size, format: Format) -> Result<(), ViewerError> {
    if size.area() > MAX_PIXELS {
        return Err(ViewerError::ResourceLimit {
            limit: "375 MP",
            actual: size.area(),
        });
    }
    if size.w == 0 || size.h == 0 {
        return Err(ViewerError::Corrupt {
            detail: format!("{} image has zero size", format.display_name()),
        });
    }
    Ok(())
}

pub(crate) fn io_error(path: &Path, error: &std::io::Error) -> ViewerError {
    ViewerError::Io {
        path: path.to_path_buf(),
        kind: error.kind(),
    }
}

pub(crate) fn corrupt(error: impl std::fmt::Display) -> ViewerError {
    ViewerError::Corrupt {
        detail: error.to_string(),
    }
}

pub(crate) fn clamp_delay(delay: std::time::Duration) -> std::time::Duration {
    if delay < std::time::Duration::from_millis(20) {
        std::time::Duration::from_millis(100)
    } else {
        delay
    }
}

pub(crate) fn meta(
    format: Format,
    size: Size,
    orientation: Orientation,
    icc_profile: Option<Vec<u8>>,
    frame_count: u32,
    delays: Vec<std::time::Duration>,
    capabilities: crate::core::Capabilities,
) -> crate::core::SourceMeta {
    crate::core::SourceMeta {
        format,
        frame_count,
        page: 0,
        delays,
        orientation,
        icc_profile,
        capabilities,
        size,
    }
}

pub(crate) fn frame(
    width: u32,
    height: u32,
    rgba8: Vec<u8>,
    orientation: Orientation,
    icc_profile: Option<Vec<u8>>,
    delay: Option<std::time::Duration>,
) -> Frame {
    Frame {
        width,
        height,
        rgba8,
        orientation,
        icc_profile: icc_profile.map(|v| std::sync::Arc::from(v.into_boxed_slice())),
        delay,
    }
}

/// Thumbnail decode path. JPEG uses reduced-IDCT; other formats decode frame 0
/// and let the thumbnail lane resize (spec §4.7: only JPEG has `Fast`).
pub fn decode_thumbnail(
    path: &Path,
    format: Format,
    max_dimension: u32,
) -> Result<(Vec<u8>, Size, Orientation), ViewerError> {
    let metadata = read_metadata(path, format);
    if format == Format::Jpeg {
        let (pixels, size) = jpeg::decode_scaled(path, max_dimension)?;
        return Ok((pixels, size, metadata.orientation));
    }
    if format == Format::Pdf {
        return pdf::thumbnail(path, max_dimension);
    }
    let (mut source, _) = open_source(path)?;
    let req = crate::core::RenderRequest {
        max_dimension: Some(max_dimension),
        quality: crate::core::DecodeQuality::Fast,
    };
    let frame = source.frame(0, &req)?;
    Ok((
        frame.rgba8,
        Size::new(frame.width, frame.height),
        frame.orientation,
    ))
}
