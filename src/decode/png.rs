//! PNG / APNG: `png` for still frames and a hand-rolled APNG disposer/blender.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use png::{BlendOp, ColorType, DecodingError, DisposeOp, Transformations};

use crate::core::{
    Capabilities, Format, Frame, ImageSource, Orientation, RenderRequest, Size, SourceMeta,
    ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, clamp_delay, corrupt, frame, io_error, meta};

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let reader = decoder.read_info().map_err(|e| map_error(path, e))?;
    let info = reader.info();
    let size = Size::new(info.width, info.height);
    check_size(size, Format::Png)?;
    let animated = info.animation_control.is_some();
    if animated {
        let frame_count = info
            .animation_control
            .as_ref()
            .map(|a| a.num_frames)
            .unwrap_or(1)
            .max(1);
        let mut delays = apng_delays(path).unwrap_or_default();
        if delays.len() != frame_count as usize {
            delays = vec![Duration::from_millis(100); frame_count as usize];
        }
        let delays = delays.into_iter().map(clamp_delay).collect::<Vec<_>>();
        let source = ApngSource::new(
            path.to_path_buf(),
            metadata,
            size,
            reader,
            frame_count,
            delays,
        )?;
        return Ok(Box::new(source));
    }

    // v1.2: no pixels at open. The frame is decoded (and box-downsampled)
    // when a view actually asks for it (ADR-0009).
    let meta = meta(
        Format::Png,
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
    Ok(Box::new(StaticPng {
        path: path.to_path_buf(),
        meta,
        frame: None,
        exif: metadata.exif,
    }))
}

struct StaticPng {
    path: PathBuf,
    meta: SourceMeta,
    frame: Option<Frame>,
    exif: Option<Arc<[u8]>>,
}

impl ImageSource for StaticPng {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(corrupt("PNG has a single frame"));
        }
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        decode_frame(
            &self.path,
            self.meta.orientation,
            self.meta.icc_profile.clone(),
            req,
        )
    }

    fn frame_scaled(
        &mut self,
        index: u32,
        target: u32,
        cancel: &crate::core::Cancel<'_>,
    ) -> Result<Frame, ViewerError> {
        if index != 0 {
            return Err(corrupt("PNG has a single frame"));
        }
        if let Some(frame) = self.frame.take() {
            return Ok(frame);
        }
        match stream_rows(
            &self.path,
            self.meta.orientation,
            self.meta.icc_profile.clone(),
            target,
            cancel,
        ) {
            Ok(frame) => Ok(frame),
            Err(_) => self.frame(
                0,
                &RenderRequest {
                    max_dimension: Some(target),
                    quality: crate::core::DecodeQuality::Full,
                },
            ),
        }
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

fn decode_frame(
    path: &Path,
    orientation: Orientation,
    icc: Option<Vec<u8>>,
    _req: &RenderRequest,
) -> Result<Frame, ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| map_error(path, e))?;
    let mut buf = vec![
        0u8;
        reader
            .output_buffer_size()
            .ok_or_else(|| corrupt("PNG frame is too large"))?
    ];
    let output = reader
        .next_frame(&mut buf)
        .map_err(|e| map_error(path, e))?;
    let rgba = convert(
        &buf[..output.buffer_size()],
        output.color_type,
        output.width,
        output.height,
    )?;
    Ok(frame(
        output.width,
        output.height,
        rgba,
        orientation,
        icc,
        None,
    ))
}

/// Row-streamed decode: every source row is box-averaged straight into the
/// target buffer (spec v1.2 §3.4 / S2).
fn stream_rows(
    path: &Path,
    orientation: Orientation,
    icc: Option<Vec<u8>>,
    target: u32,
    cancel: &crate::core::Cancel<'_>,
) -> Result<Frame, ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(
        Transformations::EXPAND | Transformations::STRIP_16 | Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(|e| map_error(path, e))?;
    let (w, h) = (reader.info().width, reader.info().height);
    let size = Size::new(w, h);
    check_size(size, Format::Png)?;
    let scale = (target.max(1) as f32 / w.max(h) as f32).min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);
    if tw >= w || th >= h {
        return Err(unsupported_scale());
    }
    let pixels = tw as usize * th as usize;
    let mut sums = vec![0u64; pixels * 4];
    let mut counts = vec![0u32; pixels];
    let mut sy: u32 = 0;
    while let Some(row) = reader.next_row().map_err(|e| map_error(path, e))? {
        if cancel.cancelled() {
            break;
        }
        let data = row.data();
        let ty = (sy as u64 * th as u64 / h as u64) as u32;
        // ALPHA transform guarantees RGBA8 rows.
        for x in 0..w {
            let tx = (x as u64 * tw as u64 / w as u64) as usize;
            if tx >= tw as usize {
                continue;
            }
            let si = x as usize * 4;
            if si + 4 > data.len() {
                break;
            }
            let di = (ty as usize * tw as usize + tx) * 4;
            for channel in 0..4 {
                sums[di + channel] += u64::from(data[si + channel]);
            }
            counts[ty as usize * tw as usize + tx] += 1;
        }
        sy += 1;
    }
    let mut out = vec![0u8; sums.len()];
    for (i, count) in counts.iter().enumerate() {
        let n = u64::from((*count).max(1));
        for channel in 0..4 {
            out[i * 4 + channel] = (sums[i * 4 + channel] / n) as u8;
        }
    }
    Ok(frame(tw, th, out, orientation, icc, None))
}

fn unsupported_scale() -> ViewerError {
    ViewerError::Unsupported {
        format: Format::Png,
        detail: "no reduction requested".to_owned(),
    }
}

pub struct ApngSource {
    path: PathBuf,
    meta: SourceMeta,
    size: Size,
    reader: png::Reader<BufReader<std::fs::File>>,
    canvas: Vec<u8>,
    saved: Option<Vec<u8>>,
    current: u32,
    cached: Option<Vec<u8>>,
    last_dispose: DisposeOp,
    last_rect: (u32, u32, u32, u32),
    exif: Option<Arc<[u8]>>,
}

impl ApngSource {
    fn new(
        path: PathBuf,
        metadata: SourceMetadata,
        size: Size,
        reader: png::Reader<BufReader<std::fs::File>>,
        frame_count: u32,
        delays: Vec<Duration>,
    ) -> Result<ApngSource, ViewerError> {
        let icc = metadata.icc.as_deref().map(|v| v.to_vec());
        let meta = meta(
            Format::Png,
            size,
            metadata.orientation,
            icc,
            frame_count,
            delays,
            Capabilities {
                animation: true,
                ..Capabilities::default()
            },
        );
        let mut source = ApngSource {
            path,
            meta,
            size,
            reader,
            canvas: vec![0; size.area() as usize * 4],
            saved: None,
            current: 0,
            cached: None,
            last_dispose: DisposeOp::None,
            last_rect: (0, 0, size.w, size.h),
            exif: metadata.exif,
        };
        source.decode_next()?;
        Ok(source)
    }

    fn reset(&mut self) -> Result<(), ViewerError> {
        let file = std::fs::File::open(&self.path).map_err(|e| io_error(&self.path, &e))?;
        let mut decoder = png::Decoder::new(BufReader::new(file));
        decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
        self.reader = decoder.read_info().map_err(|e| map_error(&self.path, e))?;
        self.canvas = vec![0; self.size.area() as usize * 4];
        self.saved = None;
        self.current = 0;
        self.cached = None;
        self.last_dispose = DisposeOp::None;
        self.last_rect = (0, 0, self.size.w, self.size.h);
        self.decode_next()
    }

    fn decode_next(&mut self) -> Result<(), ViewerError> {
        // Apply the previous frame's disposal before drawing this frame.
        match self.last_dispose {
            DisposeOp::None => {}
            DisposeOp::Background => {
                let (x, y, w, h) = self.last_rect;
                clear_rect(&mut self.canvas, self.size.w, x, y, w, h);
            }
            DisposeOp::Previous => {
                if let Some(saved) = self.saved.take() {
                    self.canvas.copy_from_slice(&saved);
                }
            }
        }
        let mut buf = vec![
            0u8;
            self.reader
                .output_buffer_size()
                .ok_or_else(|| corrupt("APNG frame is too large"))?
        ];
        loop {
            let output = self
                .reader
                .next_frame(&mut buf)
                .map_err(|e| map_error(&self.path, e))?;
            let Some(control) = self.reader.info().frame_control().copied() else {
                // The default image is not part of the animation; skip it.
                continue;
            };
            if control.dispose_op == DisposeOp::Previous {
                self.saved = Some(self.canvas.clone());
            }
            let rgba = convert(
                &buf[..output.buffer_size()],
                output.color_type,
                output.width,
                output.height,
            )?;
            blend_rect(
                &mut self.canvas,
                self.size.w,
                &rgba,
                control.width,
                control.height,
                control.x_offset,
                control.y_offset,
                control.blend_op,
            );
            self.last_dispose = control.dispose_op;
            self.last_rect = (
                control.x_offset,
                control.y_offset,
                control.width,
                control.height,
            );
            self.current = if self.cached.is_none() {
                0
            } else {
                self.current + 1
            };
            self.cached = Some(self.canvas.clone());
            return Ok(());
        }
    }

    fn seek(&mut self, index: u32) -> Result<(), ViewerError> {
        if index < self.current {
            self.reset()?;
        }
        while self.current < index {
            self.decode_next()?;
        }
        Ok(())
    }
}

impl ImageSource for ApngSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index >= self.meta.frame_count {
            return Err(corrupt("APNG frame index out of range"));
        }
        if index != self.current {
            self.seek(index)?;
        }
        let pixels = self
            .cached
            .clone()
            .ok_or_else(|| corrupt("APNG frame was not decoded"))?;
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

fn convert(data: &[u8], color: ColorType, width: u32, height: u32) -> Result<Vec<u8>, ViewerError> {
    let pixels = width as usize * height as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    match color {
        ColorType::Rgba => {
            if data.len() < pixels * 4 {
                return Err(corrupt("PNG frame is truncated"));
            }
            out.extend_from_slice(&data[..pixels * 4]);
        }
        ColorType::Rgb => {
            if data.len() < pixels * 3 {
                return Err(corrupt("PNG frame is truncated"));
            }
            for px in data[..pixels * 3].as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        ColorType::Grayscale => {
            if data.len() < pixels {
                return Err(corrupt("PNG frame is truncated"));
            }
            for &v in &data[..pixels] {
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        ColorType::GrayscaleAlpha => {
            if data.len() < pixels * 2 {
                return Err(corrupt("PNG frame is truncated"));
            }
            for px in data[..pixels * 2].as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        other => {
            return Err(ViewerError::Unsupported {
                format: Format::Png,
                detail: format!("color type {other:?}"),
            });
        }
    }
    Ok(out)
}

fn clear_rect(canvas: &mut [u8], canvas_w: u32, x: u32, y: u32, w: u32, h: u32) {
    for yy in y..(y + h).min(canvas_h(canvas, canvas_w)) {
        let start = (yy as usize * canvas_w as usize + x as usize) * 4;
        let end = start + w as usize * 4;
        if end <= canvas.len() {
            canvas[start..end].fill(0);
        }
    }
}

fn canvas_h(canvas: &[u8], canvas_w: u32) -> u32 {
    (canvas.len() / 4 / canvas_w.max(1) as usize) as u32
}

#[allow(clippy::too_many_arguments)]
fn blend_rect(
    canvas: &mut [u8],
    canvas_w: u32,
    src: &[u8],
    w: u32,
    h: u32,
    x: u32,
    y: u32,
    blend: BlendOp,
) {
    for row in 0..h {
        let cy = y + row;
        if cy >= canvas_h(canvas, canvas_w) {
            break;
        }
        for col in 0..w {
            let cx = x + col;
            if cx >= canvas_w {
                break;
            }
            let si = (row as usize * w as usize + col as usize) * 4;
            let ci = (cy as usize * canvas_w as usize + cx as usize) * 4;
            if si + 4 > src.len() || ci + 4 > canvas.len() {
                continue;
            }
            match blend {
                BlendOp::Source => canvas[ci..ci + 4].copy_from_slice(&src[si..si + 4]),
                BlendOp::Over => {
                    let sa = u32::from(src[si + 3]);
                    if sa == 0 {
                        continue;
                    }
                    if sa == 255 {
                        canvas[ci..ci + 4].copy_from_slice(&src[si..si + 4]);
                        continue;
                    }
                    let da = u32::from(canvas[ci + 3]);
                    let out_a = sa * 255 + da * (255 - sa);
                    for c in 0..3 {
                        let sc = u32::from(src[si + c]) * sa * 255;
                        let dc = u32::from(canvas[ci + c]) * da * (255 - sa);
                        canvas[ci + c] = ((sc + dc) / out_a.max(1)) as u8;
                    }
                    canvas[ci + 3] = (out_a / 255) as u8;
                }
            }
        }
    }
}

/// APNG delays read from `fcTL` chunks, avoiding a decode pass.
fn apng_delays(path: &Path) -> Result<Vec<Duration>, ViewerError> {
    let mut file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(8))
        .map_err(|e| io_error(path, &e))?;
    let mut delays = Vec::new();
    let mut header = [0u8; 8];
    loop {
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as u64;
        let kind = [header[4], header[5], header[6], header[7]];
        if kind == *b"fcTL" && len >= 26 {
            let mut payload = [0u8; 26];
            if file.read_exact(&mut payload).is_err() {
                break;
            }
            let num = u16::from_be_bytes([payload[20], payload[21]]);
            let den = u16::from_be_bytes([payload[22], payload[23]]);
            delays.push(Duration::from_millis(delay_ms(num, den)));
            file.seek(SeekFrom::Current((len - 26) as i64))
                .map_err(|e| io_error(path, &e))?;
        } else {
            file.seek(SeekFrom::Current(len as i64))
                .map_err(|e| io_error(path, &e))?;
        }
        file.seek(SeekFrom::Current(4))
            .map_err(|e| io_error(path, &e))?;
        if kind == *b"IEND" {
            break;
        }
    }
    Ok(delays)
}

fn delay_ms(num: u16, den: u16) -> u64 {
    let den = if den == 0 { 100 } else { den };
    (u64::from(num) * 1000 / u64::from(den)).max(1)
}

fn map_error(path: &Path, error: DecodingError) -> ViewerError {
    match error {
        DecodingError::IoError(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            corrupt("truncated PNG")
        }
        DecodingError::IoError(e) => io_error(path, &e),
        DecodingError::LimitsExceeded => ViewerError::ResourceLimit {
            limit: "decoder limits",
            actual: 0,
        },
        DecodingError::Parameter(p) => corrupt(p.to_string()),
        DecodingError::Format(f) => corrupt(f.to_string()),
    }
}
