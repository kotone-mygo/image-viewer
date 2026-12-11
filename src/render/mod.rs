//! CPU Pyramid / Tile / fit rendering (ADR-0001, spec §3.4).
//!
//! Levels are stored in *source orientation*; every display pixel is sampled
//! through the Orientation + Edit affine, so pixels are never copied just to
//! rotate them.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use fast_image_resize as fir;
use rayon::prelude::*;

use crate::core::{
    display_size, display_transform, Affine, Edit, Format, Orientation, Rect, Size, TileKey,
    ViewerError,
};

pub const TILE: u32 = 512;
/// 1.5 GB decoded bytes (spec §3.5).
pub const DECODED_BUDGET: usize = 1_500_000_000;
/// 256 MB of texture memory (spec §3.5).
pub const VRAM_BUDGET: usize = 256 * 1024 * 1024;
/// Per-frame texture upload budget (spec §3.5).
pub const UPLOAD_BUDGET: usize = 16 * 1024 * 1024;
/// Scalable sources render at most this edge per call (spec §3.4).
pub const SCALABLE_MAX_EDGE: u32 = 16_384;
/// Scalable sources render at most 64 MP per call (spec §3.4).
pub const SCALABLE_MAX_PIXELS: u64 = 64_000_000;
/// PDF Actual Size is 96 dpi; its render is capped at 600 dpi (spec §3.4).
pub const PDF_MAX_DPI: f32 = 600.0;
pub const PDF_ACTUAL_DPI: f32 = 96.0;

/// Target pixel size for a scalable render: Actual Size × zoom, then clamped
/// to the format cap, the 64 MP budget and the adapter texture limit. The GPU
/// upscales whatever the cap removed (spec §3.4).
pub fn scalable_target(format: Format, display: Size, zoom: f32, texture_limit: u32) -> Size {
    let mut scale = zoom.max(0.000_1);
    if format == Format::Pdf {
        scale = scale.min(PDF_MAX_DPI / PDF_ACTUAL_DPI);
    }
    let mut w = (display.w as f32 * scale).round().max(1.0);
    let mut h = (display.h as f32 * scale).round().max(1.0);
    let edge_cap = SCALABLE_MAX_EDGE.min(texture_limit.max(1)) as f32;
    let edge = w.max(h);
    if edge > edge_cap {
        let factor = edge_cap / edge;
        w = (w * factor).round().max(1.0);
        h = (h * factor).round().max(1.0);
    }
    let area = w * h;
    if area > SCALABLE_MAX_PIXELS as f32 {
        let factor = (SCALABLE_MAX_PIXELS as f32 / area).sqrt();
        w = (w * factor).round().max(1.0);
        h = (h * factor).round().max(1.0);
    }
    Size::new(w as u32, h as u32)
}

pub struct Level {
    pub k: u32,
    pub size: Size,
    /// RGBA8, source orientation.
    pub data: Arc<Vec<u8>>,
}

impl Level {
    pub fn new(k: u32, size: Size, data: Arc<Vec<u8>>) -> Level {
        Level { k, size, data }
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }
}

/// `w >> k`, never zero.
pub fn level_size(size: Size, k: u32) -> Size {
    let s = 1u32.checked_shl(k).unwrap_or(u32::MAX);
    Size::new((size.w / s).max(1), (size.h / s).max(1))
}

/// Display size at level k, rounded up so the last edge is fully covered.
pub fn level_display_size(display: Size, k: u32) -> Size {
    let s = 1u32.checked_shl(k).unwrap_or(u32::MAX);
    Size::new(display.w.div_ceil(s).max(1), display.h.div_ceil(s).max(1))
}

/// Pick the finest Level whose resolution is at least the target screen size
/// (spec §3.4 step 2). Returns 0 when the target is larger than the image.
pub fn select_level(display: Size, target: Size, max_level: u32) -> u32 {
    let mut best = 0;
    for k in 1..=max_level {
        let s = level_display_size(display, k);
        if s.w >= target.w && s.h >= target.h {
            best = k;
        } else {
            break;
        }
    }
    best
}

/// Tile keys covering `rect` (full display coordinates) plus a one-tile ring.
pub fn visible_tile_keys(display: Size, level: u32, rect: Rect) -> Vec<TileKey> {
    let dl = level_display_size(display, level);
    let cols = dl.w.div_ceil(TILE).max(1);
    let rows = dl.h.div_ceil(TILE).max(1);
    let span = TILE.saturating_mul(1u32.checked_shl(level).unwrap_or(u32::MAX));
    let clamped = Rect::new(
        rect.x.min(display.w),
        rect.y.min(display.h),
        rect.w.min(display.w),
        rect.h.min(display.h),
    );
    let x0 = (clamped.x / span).saturating_sub(1);
    let y0 = (clamped.y / span).saturating_sub(1);
    let x1 = ((clamped.right().saturating_sub(1)) / span + 1).min(cols - 1);
    let y1 = ((clamped.bottom().saturating_sub(1)) / span + 1).min(rows - 1);
    let mut keys = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            keys.push(TileKey { level, x, y });
        }
    }
    keys
}

/// Highest useful level for a source/image size.
pub fn max_level(display: Size) -> u32 {
    let mut k = 0;
    while level_display_size(display, k + 1).w > 1 || level_display_size(display, k + 1).h > 1 {
        k += 1;
        if k > 30 {
            break;
        }
    }
    k
}

/// Byte-accounted LRU of Pyramid levels. Level 0 is pinned (spec §3.5).
pub struct Pyramid {
    levels: HashMap<u32, Arc<Level>>,
    order: VecDeque<u32>,
    bytes: usize,
    budget: usize,
}

impl Pyramid {
    pub fn new(level0: Arc<Level>, budget: usize) -> Pyramid {
        let mut pyramid = Pyramid {
            levels: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            budget,
        };
        pyramid.bytes = level0.bytes();
        pyramid.levels.insert(0, level0);
        pyramid.order.push_back(0);
        pyramid
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn level0(&self) -> Arc<Level> {
        self.levels.get(&0).expect("level 0 pinned").clone()
    }

    /// Build a level if needed, evicting unreferenced levels beyond budget.
    pub fn get_or_build(&mut self, k: u32) -> Result<Arc<Level>, ViewerError> {
        if let Some(level) = self.levels.get(&k).cloned() {
            self.touch(k);
            return Ok(level);
        }
        let base = self.level0();
        let target = level_size(base.size, k);
        let data = downsample(&base, target)?;
        let level = Arc::new(Level::new(k, target, Arc::new(data)));
        self.bytes += level.bytes();
        self.levels.insert(k, level.clone());
        self.order.push_back(k);
        self.evict();
        Ok(level)
    }

    fn touch(&mut self, k: u32) {
        if let Some(pos) = self.order.iter().position(|&x| x == k) {
            self.order.remove(pos);
        }
        self.order.push_back(k);
    }

    fn evict(&mut self) {
        while self.bytes > self.budget {
            let Some(k) = self.order.iter().copied().find(|&k| k != 0) else {
                break;
            };
            if let Some(level) = self.levels.remove(&k) {
                self.bytes = self.bytes.saturating_sub(level.bytes());
            }
            if let Some(pos) = self.order.iter().position(|&x| x == k) {
                self.order.remove(pos);
            }
        }
    }
}

/// Box-downsample level 0 to `target`, directly from level 0 (spec §3.4 step 6).
pub fn downsample(base: &Level, target: Size) -> Result<Vec<u8>, ViewerError> {
    let src =
        fir::images::ImageRef::new(base.size.w, base.size.h, &base.data, fir::PixelType::U8x4)
            .map_err(|e| ViewerError::internal(format!("level source: {e}")))?;
    let mut dst = fir::images::Image::new(target.w, target.h, fir::PixelType::U8x4);
    let options =
        fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Box));
    fir::Resizer::new()
        .resize(&src, &mut dst, &options)
        .map_err(|e| ViewerError::internal(format!("level resize: {e}")))?;
    Ok(dst.into_vec())
}

/// Resize/letterbox-free scale used by the fit path and thumbnails.
pub fn resize_rgba(
    data: &[u8],
    src: Size,
    target: Size,
    algorithm: fir::ResizeAlg,
) -> Result<Vec<u8>, ViewerError> {
    if src == target {
        return Ok(data.to_vec());
    }
    let src = fir::images::ImageRef::new(src.w, src.h, data, fir::PixelType::U8x4)
        .map_err(|e| ViewerError::internal(format!("resize source: {e}")))?;
    let mut dst = fir::images::Image::new(target.w, target.h, fir::PixelType::U8x4);
    let options = fir::ResizeOptions::new().resize_alg(algorithm);
    fir::Resizer::new()
        .resize(&src, &mut dst, &options)
        .map_err(|e| ViewerError::internal(format!("resize: {e}")))?;
    Ok(dst.into_vec())
}

/// Long-edge thumbnail resize with a box filter (256 px cache).
pub fn thumbnail_rgba(
    data: &[u8],
    src: Size,
    long_edge: u32,
) -> Result<(Vec<u8>, Size), ViewerError> {
    let scale = long_edge as f32 / src.w.max(src.h) as f32;
    let target = Size::new(
        ((src.w as f32 * scale).round() as u32).max(1),
        ((src.h as f32 * scale).round() as u32).max(1),
    );
    let pixels = resize_rgba(
        data,
        src,
        target,
        fir::ResizeAlg::Convolution(fir::FilterType::Box),
    )?;
    Ok((pixels, target))
}

/// Full-resolution display pixels for Save As: Orientation → Rotation → Crop,
/// exact 1:1 copy (spec §6.5.4).
pub fn output_pixels(
    source: &[u8],
    src: Size,
    orientation: Orientation,
    edits: &[Edit],
) -> (Vec<u8>, Size) {
    let display = display_size(src, orientation, edits);
    let transform = display_transform(src, orientation, edits);
    let mut out = vec![0u8; display.area() as usize * 4];
    let row = display.w as usize * 4;
    out.par_chunks_mut(row).enumerate().for_each(|(y, row)| {
        for x in 0..display.w {
            let (sx, sy) = transform.map_center(x, y as u32);
            let s = ((sy as usize) * src.w as usize + sx as usize) * 4;
            row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&source[s..s + 4]);
        }
    });
    (out, display)
}

/// Fit path: one display-size RGBA texture.
pub fn fit_pixels(
    level: &Level,
    full_display: Size,
    transform: Affine,
    out: Size,
) -> Result<Vec<u8>, ViewerError> {
    if out.is_empty() {
        return Ok(Vec::new());
    }
    let scale = 1u64 << level.k;
    let axis_aligned = transform.a == 1 && transform.b == 0 && transform.c == 0 && transform.d == 1;
    if axis_aligned && transform.tx >= 0 && transform.ty >= 0 {
        // Common path: crop an axis-aligned source region and let FIR do a
        // proper area resize (spec §3.4 step 3).
        let left = (transform.tx as f64 / scale as f64).clamp(0.0, level.size.w as f64);
        let top = (transform.ty as f64 / scale as f64).clamp(0.0, level.size.h as f64);
        // Level sizes are floor-divided, so the requested display width can be
        // up to one destination pixel wider than the remaining level. Clamp the
        // crop box to the level boundaries (FIR rejects an out-of-bounds crop).
        let width = (full_display.w as f64 / scale as f64).min(level.size.w as f64 - left);
        let height = (full_display.h as f64 / scale as f64).min(level.size.h as f64 - top);
        if width <= 0.0 || height <= 0.0 {
            return Ok(vec![0; out.area() as usize * 4]);
        }
        let src = fir::images::ImageRef::new(
            level.size.w,
            level.size.h,
            &level.data,
            fir::PixelType::U8x4,
        )
        .map_err(|e| ViewerError::internal(format!("fit source: {e}")))?;
        let mut dst = fir::images::Image::new(out.w, out.h, fir::PixelType::U8x4);
        let options = fir::ResizeOptions::new()
            .resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Box))
            .crop(left, top, width, height);
        fir::Resizer::new()
            .resize(&src, &mut dst, &options)
            .map_err(|e| ViewerError::internal(format!("fit resize: {e}")))?;
        return Ok(dst.into_vec());
    }

    let step_x = full_display.w as f32 / out.w as f32;
    let step_y = full_display.h as f32 / out.h as f32;
    let nearest = false;
    Ok(sample_grid(out, |x, y| {
        let dx = (x as f32 + 0.5) * step_x;
        let dy = (y as f32 + 0.5) * step_y;
        let (sx, sy) = map_f32(transform, dx, dy);
        sample(level, sx / scale as f32, sy / scale as f32, nearest)
    }))
}

/// Pixel size of a tile at the edge of the display (normally 512²).
pub fn tile_pixel_size(display: Size, key: TileKey) -> Size {
    let dl = level_display_size(display, key.level);
    Size::new(
        dl.w.saturating_sub(key.x * TILE).clamp(1, TILE),
        dl.h.saturating_sub(key.y * TILE).clamp(1, TILE),
    )
}

/// Full-display-coordinate rectangle covered by a tile.
pub fn tile_full_rect(display: Size, key: TileKey) -> Rect {
    let span = TILE.saturating_mul(1u32.checked_shl(key.level).unwrap_or(u32::MAX));
    let x0 = key.x.saturating_mul(span).min(display.w);
    let y0 = key.y.saturating_mul(span).min(display.h);
    let x1 = (x0.saturating_add(span)).min(display.w).max(x0 + 1);
    let y1 = (y0.saturating_add(span)).min(display.h).max(y0 + 1);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Tile path: upright display-oriented 512² tile pixels.
pub fn tile_pixels(
    level: &Level,
    full_display: Size,
    transform: Affine,
    key: TileKey,
    nearest: bool,
) -> (Vec<u8>, Size) {
    let size = tile_pixel_size(full_display, key);
    let scale = 1u64 << key.level;
    let step = scale as f32;
    let origin_x = key.x * TILE;
    let origin_y = key.y * TILE;
    let pixels = sample_grid(size, |x, y| {
        let dx = (origin_x + x) as f32 * step + step * 0.5;
        let dy = (origin_y + y) as f32 * step + step * 0.5;
        let (sx, sy) = map_f32(transform, dx, dy);
        sample(level, sx / step, sy / step, nearest)
    });
    (pixels, size)
}

fn map_f32(transform: Affine, x: f32, y: f32) -> (f32, f32) {
    (
        transform.a as f32 * x + transform.b as f32 * y + transform.tx as f32,
        transform.c as f32 * x + transform.d as f32 * y + transform.ty as f32,
    )
}

fn sample_grid<F>(size: Size, f: F) -> Vec<u8>
where
    F: Fn(u32, u32) -> [u8; 4] + Sync,
{
    let row = size.w as usize * 4;
    let mut out = vec![0u8; row * size.h as usize];
    if size.area() >= 65_536 {
        out.par_chunks_mut(row).enumerate().for_each(|(y, row)| {
            for x in 0..size.w {
                let px = f(x, y as u32);
                row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&px);
            }
        });
    } else {
        for (y, row) in out.chunks_mut(row).enumerate() {
            for x in 0..size.w {
                let px = f(x, y as u32);
                row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&px);
            }
        }
    }
    out
}

/// Sample at a continuous source coordinate (pixel corners); the level's pixel
/// centres are at half-integer positions.
fn sample(level: &Level, x: f32, y: f32, nearest: bool) -> [u8; 4] {
    let w = level.size.w as i32;
    let h = level.size.h as i32;
    let x = x.clamp(0.0, w.max(1) as f32);
    let y = y.clamp(0.0, h.max(1) as f32);
    let px = |ix: i32, iy: i32| -> [u8; 4] {
        let ix = ix.clamp(0, w - 1) as usize;
        let iy = iy.clamp(0, h - 1) as usize;
        let i = (iy * w as usize + ix) * 4;
        [
            level.data[i],
            level.data[i + 1],
            level.data[i + 2],
            level.data[i + 3],
        ]
    };
    if nearest {
        return px(x.floor() as i32, y.floor() as i32);
    }
    let u = x - 0.5;
    let v = y - 0.5;
    let x0 = u.floor() as i32;
    let y0 = v.floor() as i32;
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;
    let p00 = px(x0, y0);
    let p10 = px(x0 + 1, y0);
    let p01 = px(x0, y0 + 1);
    let p11 = px(x0 + 1, y0 + 1);
    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
        let bottom = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
        out[c] = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Edit, Orientation, Rect};

    fn solid(size: Size, color: [u8; 4]) -> Vec<u8> {
        let mut v = Vec::with_capacity(size.area() as usize * 4);
        for _ in 0..size.area() {
            v.extend_from_slice(&color);
        }
        v
    }

    /// 2×2: red, green / blue, white.
    fn quad() -> Vec<u8> {
        vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ]
    }

    #[test]
    fn level_sizes_floor_and_min_one() {
        assert_eq!(level_size(Size::new(1000, 500), 0), Size::new(1000, 500));
        assert_eq!(level_size(Size::new(1000, 500), 1), Size::new(500, 250));
        assert_eq!(level_size(Size::new(3, 3), 4), Size::new(1, 1));
        assert_eq!(level_display_size(Size::new(101, 1), 1), Size::new(51, 1));
    }

    #[test]
    fn level_selection_prefers_finest_at_least_target() {
        let display = Size::new(4000, 3000);
        assert_eq!(select_level(display, Size::new(2000, 1500), 8), 1);
        assert_eq!(select_level(display, Size::new(3000, 2000), 8), 0);
        assert_eq!(select_level(display, Size::new(4000, 3000), 8), 0);
        assert_eq!(select_level(display, Size::new(5000, 5000), 8), 0);
        assert_eq!(select_level(display, Size::new(100, 100), 8), 4);
    }

    #[test]
    fn downsample_and_fit_keep_colors() {
        let base = Level::new(
            0,
            Size::new(100, 100),
            Arc::new(solid(Size::new(100, 100), [10, 20, 30, 255])),
        );
        let down = downsample(&base, Size::new(50, 50)).unwrap();
        assert_eq!(down.len(), 50 * 50 * 4);
        assert_eq!(&down[..4], &[10, 20, 30, 255]);
        let fit = fit_pixels(
            &base,
            Size::new(100, 100),
            Affine::IDENTITY,
            Size::new(25, 25),
        )
        .unwrap();
        assert_eq!(fit.len(), 25 * 25 * 4);
        assert_eq!(&fit[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn rotated_fit_maps_quad_corners() {
        // Orientation Normal, rotate CW: display 2x2 is [blue white / red green].
        let level = Level::new(0, Size::new(2, 2), Arc::new(quad()));
        let edits = [Edit::Rotate(1)];
        let transform = display_transform(Size::new(2, 2), Orientation::Normal, &edits);
        let display = display_size(Size::new(2, 2), Orientation::Normal, &edits);
        let out = fit_pixels(&level, display, transform, display).unwrap();
        assert_eq!(&out[0..4], &[0, 0, 255, 255]); // blue
        assert_eq!(&out[4..8], &[255, 0, 0, 255]); // red
        assert_eq!(&out[8..12], &[255, 255, 255, 255]); // white
        assert_eq!(&out[12..16], &[0, 255, 0, 255]); // green
    }

    #[test]
    fn crop_fit_only_returns_selection() {
        let level = Level::new(0, Size::new(2, 2), Arc::new(quad()));
        let edits = [Edit::Crop(Rect::new(1, 0, 1, 2))];
        let transform = display_transform(Size::new(2, 2), Orientation::Normal, &edits);
        let display = display_size(Size::new(2, 2), Orientation::Normal, &edits);
        assert_eq!(display, Size::new(1, 2));
        let out = fit_pixels(&level, display, transform, display).unwrap();
        assert_eq!(&out[0..4], &[0, 255, 0, 255]);
        assert_eq!(&out[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn tile_sampling_is_upright_and_complete() {
        let size = Size::new(2, 2);
        let level = Level::new(0, size, Arc::new(quad()));
        let transform = display_transform(size, Orientation::Normal, &[]);
        let key = TileKey {
            level: 0,
            x: 0,
            y: 0,
        };
        let (px, got) = tile_pixels(&level, size, transform, key, true);
        assert_eq!(got, size);
        assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        assert_eq!(&px[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn output_pixels_bakes_edits() {
        let src = quad();
        let (out, size) = output_pixels(
            &src,
            Size::new(2, 2),
            Orientation::Normal,
            &[Edit::Rotate(1)],
        );
        assert_eq!(size, Size::new(2, 2));
        assert_eq!(&out[0..4], &[0, 0, 255, 255]);
        assert_eq!(&out[12..16], &[0, 255, 0, 255]);
    }

    #[test]
    fn pyramid_evicts_levels_but_pins_zero() {
        let size = Size::new(64, 64);
        let l0 = Arc::new(Level::new(0, size, Arc::new(solid(size, [1, 2, 3, 255]))));
        let mut p = Pyramid::new(l0, 64 * 64 * 4 + 2 * 32 * 32 * 4);
        p.get_or_build(1).unwrap();
        p.get_or_build(2).unwrap();
        p.get_or_build(3).unwrap();
        assert!(p.bytes() <= p.budget());
        assert!(p.levels.contains_key(&0));
    }

    #[test]
    fn scalable_target_tracks_zoom_and_caps() {
        let display = Size::new(1000, 500);
        assert_eq!(
            scalable_target(Format::Svg, display, 2.0, 8192),
            Size::new(2000, 1000)
        );
        // Adapter texture limit caps the render; the GPU upscales the rest.
        assert_eq!(
            scalable_target(Format::Svg, display, 16.0, 8192),
            Size::new(8192, 4096)
        );
        // The 64 MP budget also caps a square render.
        let big = scalable_target(Format::Svg, Size::new(20000, 20000), 1.0, 32768);
        assert!(big.area() <= SCALABLE_MAX_PIXELS);
        // PDF is capped at 600 dpi, i.e. 6.25× the 96 dpi page.
        assert_eq!(
            scalable_target(Format::Pdf, Size::new(794, 1123), 16.0, 8192),
            Size::new(
                (794.0f32 * 6.25).round() as u32,
                (1123.0f32 * 6.25).round() as u32
            )
        );
    }
}
