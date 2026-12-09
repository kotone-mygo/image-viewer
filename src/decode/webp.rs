//! WebP still and animation support through `image-webp`.

use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use image_webp::WebPDecoder;

use crate::core::{
    Capabilities, Format, Frame, ImageSource, RenderRequest, Size, SourceMeta, ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, clamp_delay, corrupt, frame, io_error, meta};

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = WebPDecoder::new(BufReader::new(file)).map_err(corrupt)?;
    let (width, height) = decoder.dimensions();
    let size = Size::new(width, height);
    check_size(size, Format::WebP)?;
    let animated = decoder.is_animated();
    if animated {
        let frame_count = decoder.num_frames().max(1);
        let mut delays = webp_delays(path).unwrap_or_default();
        if delays.len() != frame_count as usize {
            delays = vec![Duration::from_millis(100); frame_count as usize];
        }
        let delays = delays.into_iter().map(clamp_delay).collect::<Vec<_>>();
        let mut source = AnimatedWebp {
            meta: meta(
                Format::WebP,
                size,
                metadata.orientation,
                metadata.icc.as_deref().map(|v| v.to_vec()),
                frame_count,
                delays,
                Capabilities {
                    animation: true,
                    ..Capabilities::default()
                },
            ),
            size,
            decoder: Some(decoder),
            current: u32::MAX,
            cached: None,
            exif: metadata.exif,
        };
        source.decode_next()?;
        return Ok(Box::new(source));
    }

    let mut buf = vec![
        0u8;
        decoder
            .output_buffer_size()
            .ok_or_else(|| corrupt("WebP frame is too large"))?
    ];
    decoder.read_image(&mut buf).map_err(corrupt)?;
    let rgba = to_rgba(&buf, decoder.has_alpha(), size);
    let icc = metadata.icc.as_deref().map(|v| v.to_vec());
    let frame = frame(width, height, rgba, metadata.orientation, icc.clone(), None);
    let meta = meta(
        Format::WebP,
        size,
        metadata.orientation,
        icc,
        1,
        Vec::new(),
        Capabilities {
            editable: true,
            ..Capabilities::default()
        },
    );
    Ok(Box::new(StaticWebp {
        meta,
        frame: Some(frame),
        exif: metadata.exif,
    }))
}

struct StaticWebp {
    meta: SourceMeta,
    frame: Option<Frame>,
    exif: Option<Arc<[u8]>>,
}

impl ImageSource for StaticWebp {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(corrupt("WebP has a single frame"));
        }
        self.frame
            .take()
            .ok_or_else(|| corrupt("WebP frame was already consumed"))
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

struct AnimatedWebp {
    meta: SourceMeta,
    size: Size,
    decoder: Option<WebPDecoder<BufReader<std::fs::File>>>,
    current: u32,
    cached: Option<Vec<u8>>,
    exif: Option<Arc<[u8]>>,
}

impl AnimatedWebp {
    fn decode_next(&mut self) -> Result<(), ViewerError> {
        let decoder = self
            .decoder
            .as_mut()
            .ok_or_else(|| ViewerError::internal("WebP decoder missing"))?;
        let mut buf = vec![
            0u8;
            decoder
                .output_buffer_size()
                .ok_or_else(|| corrupt("WebP frame is too large"))?
        ];
        decoder.read_frame(&mut buf).map_err(corrupt)?;
        self.cached = Some(to_rgba(&buf, decoder.has_alpha(), self.size));
        self.current = if self.current == u32::MAX {
            0
        } else {
            self.current + 1
        };
        Ok(())
    }

    fn reset(&mut self) -> Result<(), ViewerError> {
        if let Some(decoder) = self.decoder.as_mut() {
            decoder.reset_animation();
        }
        self.current = u32::MAX;
        self.cached = None;
        self.decode_next()
    }

    fn seek(&mut self, index: u32) -> Result<(), ViewerError> {
        if index <= self.current {
            self.reset()?;
            if index == 0 {
                return Ok(());
            }
        }
        while self.current < index {
            self.decode_next()?;
        }
        Ok(())
    }
}

impl ImageSource for AnimatedWebp {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index >= self.meta.frame_count {
            return Err(corrupt("WebP frame index out of range"));
        }
        if index != self.current {
            self.seek(index)?;
        }
        let pixels = self
            .cached
            .clone()
            .ok_or_else(|| corrupt("WebP frame was not decoded"))?;
        Ok(frame(
            self.size.w,
            self.size.h,
            pixels,
            self.meta.orientation,
            self.meta.icc_profile.clone(),
            self.meta.delays.get(index as usize).copied(),
        ))
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

fn to_rgba(data: &[u8], alpha: bool, size: Size) -> Vec<u8> {
    let pixels = size.area() as usize;
    if alpha {
        data[..data.len().min(pixels * 4)].to_vec()
    } else {
        let mut out = Vec::with_capacity(pixels * 4);
        for px in data[..data.len().min(pixels * 3)].as_chunks::<3>().0 {
            out.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        out
    }
}

/// Read per-frame durations straight from `ANMF` chunks.
fn webp_delays(path: &Path) -> Result<Vec<Duration>, ViewerError> {
    let mut file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut riff = [0u8; 12];
    file.read_exact(&mut riff).map_err(|e| io_error(path, &e))?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WEBP" {
        return Err(corrupt("not a WebP container"));
    }
    let mut delays = Vec::new();
    let mut head = [0u8; 8];
    loop {
        if file.read_exact(&mut head).is_err() {
            break;
        }
        let kind = [head[0], head[1], head[2], head[3]];
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as u64;
        let padded = len + (len & 1);
        if &kind == b"ANMF" && len >= 16 {
            let mut payload = [0u8; 16];
            file.read_exact(&mut payload)
                .map_err(|e| io_error(path, &e))?;
            let ms = u64::from(payload[12])
                | (u64::from(payload[13]) << 8)
                | (u64::from(payload[14]) << 16);
            delays.push(Duration::from_millis(ms));
            file.seek(SeekFrom::Current((padded - 16) as i64))
                .map_err(|e| io_error(path, &e))?;
        } else {
            file.seek(SeekFrom::Current(padded as i64))
                .map_err(|e| io_error(path, &e))?;
        }
    }
    Ok(delays)
}
