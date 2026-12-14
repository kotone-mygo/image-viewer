//! JPEG decoder: reduced-IDCT for `Fast` thumbnails, full IDCT for display.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jpeg_decoder::{Decoder, PixelFormat};

use crate::core::{
    Capabilities, DecodeQuality, Format, Frame, ImageSource, Orientation, RenderRequest, Size,
    SourceMeta, ViewerError,
};

use super::metadata::SourceMetadata;
use super::{corrupt, frame, io_error, meta};

pub struct JpegSource {
    path: PathBuf,
    meta: SourceMeta,
    frame: Option<Frame>,
    exif: Option<Arc<[u8]>>,
}

impl JpegSource {
    pub fn open(path: &Path, metadata: SourceMetadata) -> Result<JpegSource, ViewerError> {
        // Header only: `read_info` gives the dimensions without running the
        // IDCT. Pixels are decoded on the first `frame` at the requested size
        // (ADR-0009); decoding here made every open a full-resolution decode.
        let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
        let mut decoder = Decoder::new(BufReader::new(file));
        decoder.read_info().map_err(|e| map_error(path, e))?;
        let info = decoder
            .info()
            .ok_or_else(|| corrupt("JPEG header missing"))?;
        let size = Size::new(u32::from(info.width), u32::from(info.height));
        super::check_size(size, Format::Jpeg)?;
        let meta = meta(
            Format::Jpeg,
            size,
            metadata.orientation,
            metadata.icc.as_deref().map(|v| v.to_vec()),
            1,
            Vec::new(),
            Capabilities {
                editable: true,
                ..Capabilities::default()
            },
        );
        Ok(JpegSource {
            path: path.to_path_buf(),
            meta,
            frame: None,
            exif: metadata.exif,
        })
    }
}

impl ImageSource for JpegSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(corrupt("JPEG has a single frame"));
        }
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        let (pixels, size) = decode(&self.path, req.max_dimension)?;
        Ok(frame(
            size.w,
            size.h,
            pixels,
            self.meta.orientation,
            self.meta.icc_profile.clone(),
            None,
        ))
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

/// Decode a JPEG, optionally scaled down with reduced IDCT.
pub fn decode(path: &Path, max_dimension: Option<u32>) -> Result<(Vec<u8>, Size), ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = Decoder::new(BufReader::new(file));
    let (width, height) = if let Some(max) = max_dimension {
        let max = max.clamp(1, u16::MAX as u32) as u16;
        decoder.scale(max, max).map_err(|e| map_error(path, e))?
    } else {
        decoder.read_info().map_err(|e| map_error(path, e))?;
        let info = decoder
            .info()
            .ok_or_else(|| corrupt("JPEG header missing"))?;
        (info.width, info.height)
    };
    let info = decoder
        .info()
        .ok_or_else(|| corrupt("JPEG header missing"))?;
    // The 375 MP gate runs on the *stored* dimensions before decode so an
    // oversized JPEG never allocates its full scan (spec §3.8 invariant 13).
    super::check_size(
        Size::new(u32::from(info.width), u32::from(info.height)),
        Format::Jpeg,
    )?;
    let data = decoder.decode().map_err(|e| map_error(path, e))?;
    let format = decoder
        .info()
        .ok_or_else(|| corrupt("JPEG header missing"))?
        .pixel_format;
    let size = Size::new(u32::from(width), u32::from(height));
    let rgba = to_rgba(&data, format, size)?;
    Ok((rgba, size))
}

/// Thumbnail path: reduced-IDCT decode to at least `max_dimension`.
pub fn decode_scaled(path: &Path, max_dimension: u32) -> Result<(Vec<u8>, Size), ViewerError> {
    decode(path, Some(max_dimension))
}

fn to_rgba(data: &[u8], format: PixelFormat, size: Size) -> Result<Vec<u8>, ViewerError> {
    let pixels = size.area() as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    match format {
        PixelFormat::L8 => {
            if data.len() < pixels {
                return Err(corrupt("JPEG scan is truncated"));
            }
            for &v in &data[..pixels] {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        PixelFormat::L16 => {
            if data.len() < pixels * 2 {
                return Err(corrupt("JPEG scan is truncated"));
            }
            for chunk in data[..pixels * 2].as_chunks::<2>().0 {
                let v = (u16::from_ne_bytes([chunk[0], chunk[1]]) >> 8) as u8;
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        PixelFormat::RGB24 => {
            if data.len() < pixels * 3 {
                return Err(corrupt("JPEG scan is truncated"));
            }
            for px in data[..pixels * 3].as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        PixelFormat::CMYK32 => {
            if data.len() < pixels * 4 {
                return Err(corrupt("JPEG scan is truncated"));
            }
            for px in data[..pixels * 4].as_chunks::<4>().0 {
                let k = u32::from(px[3]);
                let c = u32::from(px[0]);
                let m = u32::from(px[1]);
                let y = u32::from(px[2]);
                // Common Adobe-style inverted CMYK.
                out.extend_from_slice(&[
                    ((255 - c) * (255 - k) / 255) as u8,
                    ((255 - m) * (255 - k) / 255) as u8,
                    ((255 - y) * (255 - k) / 255) as u8,
                    255,
                ]);
            }
        }
    }
    Ok(out)
}

fn map_error(path: &Path, error: jpeg_decoder::Error) -> ViewerError {
    match error {
        jpeg_decoder::Error::Io(e) => io_error(path, &e),
        jpeg_decoder::Error::Unsupported(feature) => ViewerError::Unsupported {
            format: Format::Jpeg,
            detail: format!("{feature:?}"),
        },
        jpeg_decoder::Error::Format(detail) => corrupt(detail),
        jpeg_decoder::Error::Internal(detail) => ViewerError::internal(detail.to_string()),
    }
}

#[allow(dead_code)]
fn _assert_send() {
    fn is_send<T: Send>() {}
    is_send::<JpegSource>();
}

#[allow(dead_code)]
fn _assert_orientation(_: Orientation, _: DecodeQuality) {}
