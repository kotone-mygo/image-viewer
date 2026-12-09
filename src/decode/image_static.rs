//! BMP / ICO / QOI through the `image` crate.

use std::path::Path;
use std::sync::Arc;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, RenderRequest, Size, SourceMeta, ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, corrupt, frame, io_error, meta};

pub fn open(
    path: &Path,
    format: Format,
    metadata: SourceMetadata,
) -> Result<Box<dyn ImageSource>, ViewerError> {
    // Read only the header first: the 375 MP gate must reject before the file
    // is loaded and decoded (spec §3.8 invariant 13).
    let header = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let header = std::io::BufReader::new(header);
    use image::ImageDecoder;
    let size = match format {
        Format::Bmp => image::codecs::bmp::BmpDecoder::new(header)
            .map_err(|e| map_error(path, format, e))?
            .dimensions(),
        Format::Ico => image::codecs::ico::IcoDecoder::new(header)
            .map_err(|e| map_error(path, format, e))?
            .dimensions(),
        Format::Qoi => image::codecs::qoi::QoiDecoder::new(header)
            .map_err(|e| map_error(path, format, e))?
            .dimensions(),
        other => {
            return Err(ViewerError::internal(format!(
                "static decoder for {other:?}"
            )));
        }
    };
    let header_size = Size::new(size.0, size.1);
    check_size(header_size, format)?;

    let bytes = std::fs::read(path).map_err(|e| io_error(path, &e))?;
    let image_format = match format {
        Format::Bmp => image::ImageFormat::Bmp,
        Format::Ico => image::ImageFormat::Ico,
        Format::Qoi => image::ImageFormat::Qoi,
        other => {
            return Err(ViewerError::internal(format!(
                "static decoder for {other:?}"
            )));
        }
    };
    let image = image::load_from_memory_with_format(&bytes, image_format)
        .map_err(|e| map_error(path, format, e))?;
    let size = Size::new(image.width(), image.height());
    check_size(size, format)?;
    let rgba = image.to_rgba8().into_raw();
    let meta = meta(
        format,
        size,
        metadata.orientation,
        None,
        1,
        Vec::new(),
        Capabilities {
            editable: true,
            ..Capabilities::default()
        },
    );
    let frame = frame(size.w, size.h, rgba, metadata.orientation, None, None);
    Ok(Box::new(StaticImage {
        meta,
        frame: Some(frame),
        exif: metadata.exif,
    }))
}

struct StaticImage {
    meta: SourceMeta,
    frame: Option<Frame>,
    exif: Option<Arc<[u8]>>,
}

impl ImageSource for StaticImage {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(corrupt("still image has a single frame"));
        }
        self.frame
            .take()
            .ok_or_else(|| corrupt("frame was already consumed"))
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

fn map_error(path: &Path, format: Format, error: image::ImageError) -> ViewerError {
    match error {
        image::ImageError::IoError(e) => io_error(path, &e),
        image::ImageError::Unsupported(e) => ViewerError::Unsupported {
            format,
            detail: e.to_string(),
        },
        image::ImageError::Limits(_e) => ViewerError::ResourceLimit {
            limit: "decoder limits",
            actual: 0,
        },
        other => corrupt(other),
    }
}
