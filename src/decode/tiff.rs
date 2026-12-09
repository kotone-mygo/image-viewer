//! TIFF (first page only), with explicit photometric checks (spec §4.7).

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tiff::decoder::{Decoder, DecodingResult};
use tiff::ColorType;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, RenderRequest, Size, SourceMeta, ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, corrupt, frame, io_error, meta};

/// TIFF tag for the embedded ICC profile.
const ICC_TAG: u16 = 34675;

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = Decoder::new(BufReader::new(file)).map_err(corrupt)?;
    let (width, height) = decoder.dimensions().map_err(corrupt)?;
    let size = Size::new(width, height);
    check_size(size, Format::Tiff)?;
    let color = decoder.colortype().map_err(corrupt)?;
    let icc = decoder
        .get_tag_u8_vec(tiff::tags::Tag::Unknown(ICC_TAG))
        .ok()
        .or_else(|| metadata.icc.as_deref().map(|v| v.to_vec()));
    reject_variant(color)?;
    let result = decoder.read_image().map_err(corrupt)?;
    let rgba = match result {
        DecodingResult::U8(data) => convert_u8(&data, color, size)?,
        DecodingResult::U16(data) => convert_u16(&data, color, size)?,
        DecodingResult::F32(data) => convert_f32(&data, color, size)?,
        other => {
            return Err(ViewerError::Unsupported {
                format: Format::Tiff,
                detail: format!("sample type {other:?}"),
            });
        }
    };
    let meta = meta(
        Format::Tiff,
        size,
        metadata.orientation,
        icc.clone(),
        1,
        Vec::new(),
        Capabilities {
            editable: true,
            ..Capabilities::default()
        },
    );
    let frame = frame(width, height, rgba, metadata.orientation, icc, None);
    Ok(Box::new(TiffSource {
        path: path.to_path_buf(),
        meta,
        frame: Some(frame),
    }))
}

struct TiffSource {
    path: PathBuf,
    meta: SourceMeta,
    frame: Option<Frame>,
}

impl ImageSource for TiffSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(corrupt("TIFF exposes only the first page"));
        }
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        let mut source = open(
            &self.path,
            SourceMetadata {
                orientation: self.meta.orientation,
                icc: self
                    .meta
                    .icc_profile
                    .clone()
                    .map(|v| Arc::from(v.into_boxed_slice())),
                exif: None,
            },
        )?;
        source.frame(0, req)
    }
}

fn reject_variant(color: ColorType) -> Result<(), ViewerError> {
    match color {
        ColorType::YCbCr(_) => Err(ViewerError::Unsupported {
            format: Format::Tiff,
            detail: "YCbCr".to_owned(),
        }),
        ColorType::Lab(_) => Err(ViewerError::Unsupported {
            format: Format::Tiff,
            detail: "CIELab".to_owned(),
        }),
        ColorType::Multiband { .. } => Err(ViewerError::Unsupported {
            format: Format::Tiff,
            detail: "multiband".to_owned(),
        }),
        _ => Ok(()),
    }
}

fn convert_u8(data: &[u8], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    convert(data, color, size)
}

fn convert_u16(data: &[u16], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    let bytes: Vec<u8> = data
        .iter()
        .map(|v| ((u32::from(*v) * 255) / 65535) as u8)
        .collect();
    convert(&bytes, color, size)
}

fn convert_f32(data: &[f32], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    let bytes: Vec<u8> = data
        .iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    convert(&bytes, color, size)
}

fn convert(data: &[u8], color: ColorType, size: Size) -> Result<Vec<u8>, ViewerError> {
    let channels = 1;
    let pixels = size.area() as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    match color {
        ColorType::Gray(_) => {
            if data.len() < pixels * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for &v in &data[..pixels * channels] {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        ColorType::GrayA(_) => {
            if data.len() < pixels * 2 * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * 2 * channels].chunks_exact(2 * channels) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[channels]]);
            }
        }
        ColorType::RGB(_) | ColorType::Palette(_) => {
            if data.len() < pixels * 3 * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * 3 * channels].chunks_exact(3 * channels) {
                out.extend_from_slice(&[px[0], px[channels], px[2 * channels], 255]);
            }
        }
        ColorType::RGBA(_) => {
            if data.len() < pixels * 4 * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * 4 * channels].chunks_exact(4 * channels) {
                out.extend_from_slice(&[px[0], px[channels], px[2 * channels], px[3 * channels]]);
            }
        }
        ColorType::CMYK(_) | ColorType::CMYKA(_) => {
            let step = if matches!(color, ColorType::CMYKA(_)) {
                5
            } else {
                4
            };
            if data.len() < pixels * step * channels {
                return Err(corrupt("TIFF scan is truncated"));
            }
            for px in data[..pixels * step * channels].chunks_exact(step * channels) {
                let c = u32::from(px[0]);
                let m = u32::from(px[channels]);
                let y = u32::from(px[2 * channels]);
                let k = u32::from(px[3 * channels]);
                out.extend_from_slice(&[
                    ((255 - c) * (255 - k) / 255) as u8,
                    ((255 - m) * (255 - k) / 255) as u8,
                    ((255 - y) * (255 - k) / 255) as u8,
                    if step == 5 { px[4 * channels] } else { 255 },
                ]);
            }
        }
        ColorType::YCbCr(_) | ColorType::Lab(_) | ColorType::Multiband { .. } => {
            return Err(ViewerError::Unsupported {
                format: Format::Tiff,
                detail: "photometric interpretation".to_owned(),
            });
        }
        _ => {
            return Err(ViewerError::Unsupported {
                format: Format::Tiff,
                detail: "color type".to_owned(),
            });
        }
    }
    Ok(out)
}
