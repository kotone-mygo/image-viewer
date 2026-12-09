//! GIF: hand-rolled compositor over the `gif` crate so the source is `Send`
//! and frames can be seeked sequentially.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gif::{ColorOutput, DisposalMethod};

use crate::core::{
    Capabilities, Format, Frame, ImageSource, RenderRequest, Size, SourceMeta, ViewerError,
};

use super::metadata::SourceMetadata;
use super::{check_size, clamp_delay, corrupt, frame, io_error, meta};

pub struct GifSource {
    path: PathBuf,
    meta: SourceMeta,
    size: Size,
    decoder: gif::Decoder<BufReader<std::fs::File>>,
    canvas: Vec<u8>,
    saved: Option<Vec<u8>>,
    current: u32,
    cached: Option<Vec<u8>>,
    last_dispose: DisposalMethod,
    last_rect: (u32, u32, u32, u32),
    exif: Option<Arc<[u8]>>,
}

impl GifSource {
    pub fn open(path: &Path, metadata: SourceMetadata) -> Result<GifSource, ViewerError> {
        let delays = collect_delays(path)?;
        let frame_count = delays.len().max(1) as u32;
        let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
        let decoder = DecodeSetup::decoder(file)?;
        let width = u32::from(decoder.width());
        let height = u32::from(decoder.height());
        let size = Size::new(width, height);
        check_size(size, Format::Gif)?;
        let delays = if delays.is_empty() {
            vec![Duration::from_millis(100)]
        } else {
            delays.into_iter().map(clamp_delay).collect()
        };
        let meta = meta(
            Format::Gif,
            size,
            metadata.orientation,
            None,
            frame_count,
            delays,
            Capabilities {
                animation: frame_count > 1,
                editable: frame_count == 1,
                ..Capabilities::default()
            },
        );
        let mut source = GifSource {
            path: path.to_path_buf(),
            meta,
            size,
            decoder,
            canvas: vec![0; width as usize * height as usize * 4],
            saved: None,
            current: 0,
            cached: None,
            last_dispose: DisposalMethod::Keep,
            last_rect: (0, 0, width, height),
            exif: metadata.exif,
        };
        source.decode_next()?;
        Ok(source)
    }

    fn reset(&mut self) -> Result<(), ViewerError> {
        let file = std::fs::File::open(&self.path).map_err(|e| io_error(&self.path, &e))?;
        self.decoder = DecodeSetup::decoder(file)?;
        self.canvas = vec![0; self.size.area() as usize * 4];
        self.saved = None;
        self.current = 0;
        self.cached = None;
        self.last_dispose = DisposalMethod::Keep;
        self.last_rect = (0, 0, self.size.w, self.size.h);
        self.decode_next()
    }

    fn decode_next(&mut self) -> Result<(), ViewerError> {
        match self.last_dispose {
            DisposalMethod::Any | DisposalMethod::Keep => {}
            DisposalMethod::Background => {
                let (x, y, w, h) = self.last_rect;
                clear_rect(&mut self.canvas, self.size.w, x, y, w, h);
            }
            DisposalMethod::Previous => {
                if let Some(saved) = self.saved.take() {
                    self.canvas.copy_from_slice(&saved);
                }
            }
        }
        let (w, h, left, top, dispose, buffer) = {
            let frame = self
                .decoder
                .read_next_frame()
                .map_err(corrupt)?
                .ok_or_else(|| corrupt("GIF has no frames"))?;
            (
                u32::from(frame.width),
                u32::from(frame.height),
                u32::from(frame.left),
                u32::from(frame.top),
                frame.dispose,
                frame.buffer.to_vec(),
            )
        };
        if dispose == DisposalMethod::Previous {
            self.saved = Some(self.canvas.clone());
        }
        blend_rect(&mut self.canvas, self.size.w, &buffer, w, h, left, top);
        self.last_dispose = dispose;
        self.last_rect = (left, top, w, h);
        self.current = if self.cached.is_none() {
            0
        } else {
            self.current + 1
        };
        self.cached = Some(self.canvas.clone());
        Ok(())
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

impl ImageSource for GifSource {
    fn meta(&self) -> &SourceMeta {
        &self.meta
    }

    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index >= self.meta.frame_count {
            return Err(corrupt("GIF frame index out of range"));
        }
        if index != self.current {
            self.seek(index)?;
        }
        let pixels = self
            .cached
            .clone()
            .ok_or_else(|| corrupt("GIF frame was not decoded"))?;
        Ok(frame(
            self.size.w,
            self.size.h,
            pixels,
            self.meta.orientation,
            None,
            self.meta.delays.get(index as usize).copied(),
        ))
    }

    fn raw_exif(&self) -> Option<Arc<[u8]>> {
        self.exif.clone()
    }
}

struct DecodeSetup;

impl DecodeSetup {
    fn decoder(file: std::fs::File) -> Result<gif::Decoder<BufReader<std::fs::File>>, ViewerError> {
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(ColorOutput::RGBA);
        options.read_info(BufReader::new(file)).map_err(corrupt)
    }
}

fn collect_delays(path: &Path) -> Result<Vec<Duration>, ViewerError> {
    let file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut decoder = DecodeSetup::decoder(file)?;
    let mut delays = Vec::new();
    loop {
        match decoder.next_frame_info() {
            Ok(Some(frame)) => {
                // gif stores delay in hundredths of a second.
                delays.push(Duration::from_millis(u64::from(frame.delay) * 10));
            }
            Ok(None) => break,
            Err(e) => return Err(corrupt(e)),
        }
    }
    Ok(delays)
}

fn clear_rect(canvas: &mut [u8], canvas_w: u32, x: u32, y: u32, w: u32, h: u32) {
    let canvas_h = canvas.len() / 4 / canvas_w.max(1) as usize;
    for yy in y..(y + h).min(canvas_h as u32) {
        let start = (yy as usize * canvas_w as usize + x as usize) * 4;
        let end = start + w as usize * 4;
        if end <= canvas.len() {
            canvas[start..end].fill(0);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blend_rect(canvas: &mut [u8], canvas_w: u32, src: &[u8], w: u32, h: u32, x: u32, y: u32) {
    let canvas_h = canvas.len() / 4 / canvas_w.max(1) as usize;
    for row in 0..h {
        let cy = y + row;
        if cy as usize >= canvas_h {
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
