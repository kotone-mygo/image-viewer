//! Canvas / Tile / fit rendering (spec v1.2 §3.4, ADR-0009).
//!
//! Pixels are stored in *source orientation*; every display pixel is sampled
//! through the Orientation + Edit affine, so pixels are never copied just to
//! rotate them. A [`Canvas`] is one decoded buffer at some (possibly reduced)
//! resolution; the display size it represents comes from the source metadata.

use std::sync::Arc;

use fast_image_resize as fir;
use rayon::prelude::*;

use crate::core::{
    display_size, display_transform, Affine, Edit, Format, Orientation, Rect, Size, TileKey,
    ViewerError,
};

pub const TILE: u32 = 512;
/// Pixel budget for decoded buffers, per process (spec v1.2 §3.5).
pub const DECODED_BUDGET: usize = 512 * 1024 * 1024;
/// 256 MB of texture memory (spec v1.2 §3.5).
pub const VRAM_BUDGET: usize = 256 * 1024 * 1024;
/// Per-frame texture upload budget (spec v1.2 §3.5).
pub const UPLOAD_BUDGET: usize = 16 * 1024 * 1024;
/// Scalable sources render at most this edge per call (spec v1.1 §3.4).
pub const SCALABLE_MAX_EDGE: u32 = 16_384;
/// Scalable sources render at most 64 MP per call (spec v1.1 §3.4).
pub const SCALABLE_MAX_PIXELS: u64 = 64_000_000;
/// PDF Actual Size is 96 dpi; its render is capped at 600 dpi (spec v1.1 §3.4).
pub const PDF_MAX_DPI: f32 = 600.0;
pub const PDF_ACTUAL_DPI: f32 = 96.0;

/// Target pixel size for a scalable render: Actual Size × zoom, then clamped
/// to the format cap and the 64 MP budget. Results above the adapter texture
/// limit are split into 512² tiles by the engine (spec v1.1 §3.4).
pub fn scalable_target(format: Format, display: Size, zoom: f32) -> Size {
    let mut scale = zoom.max(0.000_1);
    if format == Format::Pdf {
        scale = scale.min(PDF_MAX_DPI / PDF_ACTUAL_DPI);
    }
    let mut w = (display.w as f32 * scale).round().max(1.0);
    let mut h = (display.h as f32 * scale).round().max(1.0);
    let edge_cap = SCALABLE_MAX_EDGE as f32;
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

/// One decoded RGBA buffer in source orientation, at whatever resolution the
/// decoder produced (full size, reduced IDCT, or a streamed render).
#[derive(Clone)]
pub struct Canvas {
    pub size: Size,
    pub data: Arc<Vec<u8>>,
}

impl Canvas {
    pub fn new(size: Size, data: Arc<Vec<u8>>) -> Canvas {
        Canvas { size, data }
    }
}

/// Tile keys covering `rect` (full display coordinates) plus a one-tile ring.
pub fn visible_tile_keys(display: Size, rect: Rect) -> Vec<TileKey> {
    let cols = display.w.div_ceil(TILE).max(1);
    let rows = display.h.div_ceil(TILE).max(1);
    let clamped = Rect::new(
        rect.x.min(display.w),
        rect.y.min(display.h),
        rect.w.min(display.w),
        rect.h.min(display.h),
    );
    let x0 = (clamped.x / TILE).saturating_sub(1);
    let y0 = (clamped.y / TILE).saturating_sub(1);
    let x1 = ((clamped.right().saturating_sub(1)) / TILE + 1).min(cols - 1);
    let y1 = ((clamped.bottom().saturating_sub(1)) / TILE + 1).min(rows - 1);
    let mut keys = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            keys.push(TileKey { x, y });
        }
    }
    keys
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

/// Fit path: one display-size RGBA texture. `full_display` is the display-space
/// size of the whole image; `canvas` may be reduced, so the mapping is
/// `canvas.size / full_display` on each axis.
pub fn fit_pixels(
    canvas: &Canvas,
    src: Size,
    display: Size,
    transform: Affine,
    out: Size,
) -> Result<Vec<u8>, ViewerError> {
    if out.is_empty() {
        return Ok(Vec::new());
    }
    if display.is_empty() || src.is_empty() || canvas.size.is_empty() {
        return Ok(vec![0; out.area() as usize * 4]);
    }
    // `transform` already maps display coordinates to *source* coordinates, so
    // the canvas ratio must be canvas/source — not canvas/display, which is
    // wrong whenever Orientation or an Edit changes the display size.
    let ratio_x = canvas.size.w as f64 / src.w as f64;
    let ratio_y = canvas.size.h as f64 / src.h as f64;
    let axis_aligned = transform.a == 1 && transform.b == 0 && transform.c == 0 && transform.d == 1;
    if axis_aligned && transform.tx >= 0 && transform.ty >= 0 {
        // Common path: crop an axis-aligned source region and let FIR do a
        // proper area resize (spec v1.2 §3.4 step 2).
        let left = (transform.tx as f64 * ratio_x).clamp(0.0, canvas.size.w as f64);
        let top = (transform.ty as f64 * ratio_y).clamp(0.0, canvas.size.h as f64);
        // The requested display width can be up to one destination pixel wider
        // than the remaining canvas; clamp the crop box to its boundaries (FIR
        // rejects an out-of-bounds crop).
        let width = (display.w as f64 * ratio_x).min(canvas.size.w as f64 - left);
        let height = (display.h as f64 * ratio_y).min(canvas.size.h as f64 - top);
        if width >= 1.0 && height >= 1.0 {
            let src = fir::images::ImageRef::new(
                canvas.size.w,
                canvas.size.h,
                &canvas.data,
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
    }

    let step_x = display.w as f32 / out.w as f32;
    let step_y = display.h as f32 / out.h as f32;
    let nearest = false;
    Ok(sample_grid(out, |x, y| {
        let dx = (x as f32 + 0.5) * step_x;
        let dy = (y as f32 + 0.5) * step_y;
        let (sx, sy) = map_f32(transform, dx, dy);
        sample(canvas, sx as f64 * ratio_x, sy as f64 * ratio_y, nearest)
    }))
}

/// Pixel size of a tile at the edge of the display (normally 512²).
pub fn tile_pixel_size(display: Size, key: TileKey) -> Size {
    Size::new(
        display.w.saturating_sub(key.x * TILE).clamp(1, TILE),
        display.h.saturating_sub(key.y * TILE).clamp(1, TILE),
    )
}

/// Full-display-coordinate rectangle covered by a tile.
pub fn tile_full_rect(display: Size, key: TileKey) -> Rect {
    let x0 = key.x.saturating_mul(TILE).min(display.w);
    let y0 = key.y.saturating_mul(TILE).min(display.h);
    let x1 = (x0.saturating_add(TILE)).min(display.w).max(x0 + 1);
    let y1 = (y0.saturating_add(TILE)).min(display.h).max(y0 + 1);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Tile path: upright display-oriented 512² tile pixels.
pub fn tile_pixels(
    canvas: &Canvas,
    src: Size,
    display: Size,
    transform: Affine,
    key: TileKey,
    nearest: bool,
) -> (Vec<u8>, Size) {
    let size = tile_pixel_size(display, key);
    let ratio_x = canvas.size.w as f64 / src.w.max(1) as f64;
    let ratio_y = canvas.size.h as f64 / src.h.max(1) as f64;
    let origin_x = key.x * TILE;
    let origin_y = key.y * TILE;
    let pixels = sample_grid(size, |x, y| {
        let dx = (origin_x + x) as f32 + 0.5;
        let dy = (origin_y + y) as f32 + 0.5;
        let (sx, sy) = map_f32(transform, dx, dy);
        sample(canvas, sx as f64 * ratio_x, sy as f64 * ratio_y, nearest)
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

/// Sample at a continuous source coordinate (pixel corners); the canvas pixel
/// centres are at half-integer positions.
fn sample(canvas: &Canvas, x: f64, y: f64, nearest: bool) -> [u8; 4] {
    let w = canvas.size.w as i32;
    let h = canvas.size.h as i32;
    if w <= 0 || h <= 0 {
        return [0; 4];
    }
    let x = x.clamp(0.0, w as f64) as f32;
    let y = y.clamp(0.0, h as f64) as f32;
    let px = |ix: i32, iy: i32| -> [u8; 4] {
        let ix = ix.clamp(0, w - 1) as usize;
        let iy = iy.clamp(0, h - 1) as usize;
        let i = (iy * w as usize + ix) * 4;
        [
            canvas.data[i],
            canvas.data[i + 1],
            canvas.data[i + 2],
            canvas.data[i + 3],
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

    fn canvas(size: Size, data: Vec<u8>) -> Canvas {
        Canvas::new(size, Arc::new(data))
    }

    #[test]
    fn fit_keeps_colors() {
        let base = canvas(
            Size::new(100, 100),
            solid(Size::new(100, 100), [10, 20, 30, 255]),
        );
        let fit = fit_pixels(
            &base,
            Size::new(100, 100),
            Size::new(100, 100),
            Affine::IDENTITY,
            Size::new(25, 25),
        )
        .unwrap();
        assert_eq!(fit.len(), 25 * 25 * 4);
        assert_eq!(&fit[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn scaled_canvas_fit_maps_the_whole_display() {
        // A decoder that returned 50×25 for a 200×100 display: the fitted
        // image must still cover the whole target, not its top-left quarter.
        let small = canvas(Size::new(50, 25), solid(Size::new(50, 25), [1, 2, 3, 255]));
        let out = fit_pixels(
            &small,
            Size::new(200, 100),
            Size::new(200, 100),
            Affine::IDENTITY,
            Size::new(100, 50),
        )
        .unwrap();
        assert_eq!(out.len(), 100 * 50 * 4);
        assert_eq!(&out[..4], &[1, 2, 3, 255]);
        let last = out.len() - 4;
        assert_eq!(&out[last..], &[1, 2, 3, 255]);
    }

    #[test]
    fn rotated_fit_maps_quad_corners() {
        // Orientation Normal, rotate CW: display 2x2 is [blue white / red green].
        let level = canvas(Size::new(2, 2), quad());
        let edits = [Edit::Rotate(1)];
        let transform = display_transform(Size::new(2, 2), Orientation::Normal, &edits);
        let display = display_size(Size::new(2, 2), Orientation::Normal, &edits);
        let out = fit_pixels(&level, Size::new(2, 2), display, transform, display).unwrap();
        assert_eq!(&out[0..4], &[0, 0, 255, 255]); // blue
        assert_eq!(&out[4..8], &[255, 0, 0, 255]); // red
        assert_eq!(&out[8..12], &[255, 255, 255, 255]); // white
        assert_eq!(&out[12..16], &[0, 255, 0, 255]); // green
    }

    #[test]
    fn crop_fit_only_returns_selection() {
        let level = canvas(Size::new(2, 2), quad());
        let edits = [Edit::Crop(Rect::new(1, 0, 1, 2))];
        let transform = display_transform(Size::new(2, 2), Orientation::Normal, &edits);
        let display = display_size(Size::new(2, 2), Orientation::Normal, &edits);
        assert_eq!(display, Size::new(1, 2));
        let out = fit_pixels(&level, Size::new(2, 2), display, transform, display).unwrap();
        assert_eq!(&out[0..4], &[0, 255, 0, 255]);
        assert_eq!(&out[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn tile_sampling_is_upright_and_complete() {
        let size = Size::new(2, 2);
        let level = canvas(size, quad());
        let transform = display_transform(size, Orientation::Normal, &[]);
        let key = TileKey { x: 0, y: 0 };
        let (px, got) = tile_pixels(&level, size, size, transform, key, true);
        assert_eq!(got, size);
        assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        assert_eq!(&px[12..16], &[255, 255, 255, 255]);
    }

    #[test]
    fn tiles_cover_the_display_and_keep_a_ring() {
        let display = Size::new(1024, 1024);
        let keys = visible_tile_keys(display, Rect::new(0, 0, 1024, 1024));
        assert_eq!(keys.len(), 4);
        assert!(keys.contains(&TileKey { x: 0, y: 0 }));
        assert!(keys.contains(&TileKey { x: 1, y: 1 }));
        // A ring tile around a small viewport keeps panning cheap.
        let ring = visible_tile_keys(display, Rect::new(512, 512, 1, 1));
        assert!(ring.len() > 1);
    }

    #[test]
    fn rotated_fit_matches_the_upright_reference() {
        // 4×2 with distinct columns: source (x, y) = x.
        let mut data = Vec::new();
        for _ in 0..2 {
            for x in 0..4u8 {
                data.extend_from_slice(&[x * 60, 0, 0, 255]);
            }
        }
        let src = canvas(Size::new(4, 2), data);
        let edits = [Edit::Rotate(1)];
        let display = display_size(Size::new(4, 2), Orientation::Normal, &edits);
        let transform = display_transform(Size::new(4, 2), Orientation::Normal, &edits);
        assert_eq!(display, Size::new(2, 4));
        let fitted = fit_pixels(&src, Size::new(4, 2), display, transform, display).unwrap();
        let (expected, expected_size) =
            output_pixels(&src.data, Size::new(4, 2), Orientation::Normal, &edits);
        assert_eq!(expected_size, display);
        assert_eq!(fitted, expected, "rotated fit must match output_pixels");
        let (tile, tile_size) = tile_pixels(
            &src,
            Size::new(4, 2),
            display,
            transform,
            TileKey { x: 0, y: 0 },
            true,
        );
        assert_eq!(tile_size, display);
        assert_eq!(tile, expected, "one tile must cover the rotated display");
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
    fn scalable_target_tracks_zoom_and_caps() {
        let display = Size::new(1000, 500);
        assert_eq!(
            scalable_target(Format::Svg, display, 2.0),
            Size::new(2000, 1000)
        );
        // The 16,384-edge cap applies; tiling happens later.
        assert_eq!(
            scalable_target(Format::Svg, Size::new(1000, 1), 32.0),
            Size::new(16384, 16)
        );
        // The 64 MP budget also caps a square render.
        let big = scalable_target(Format::Svg, Size::new(20000, 20000), 1.0);
        assert!(big.area() <= SCALABLE_MAX_PIXELS);
        // PDF is capped at 600 dpi, i.e. 6.25× the 96 dpi page.
        assert_eq!(
            scalable_target(Format::Pdf, Size::new(794, 1123), 16.0),
            Size::new(
                (794.0f32 * 6.25).round() as u32,
                (1123.0f32 * 6.25).round() as u32
            )
        );
    }
}
