//! Throwaway image loading for the GPUI slice prototype.
//!
//! Not a replacement for `ImageSource`/`Decoder`: this just loads the sample
//! JPEG/PNG files, builds BGRA `RenderImage`s, and pre-slices 512² tiles so the
//! canvas can prove out the tiled `paint_image` path on WSLg.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::imageops::thumbnail;
use image::{Frame, RgbaImage};

pub const TILE: u32 = 512;
const THUMB_EDGE: u32 = 112;

#[derive(Clone)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub image: Arc<RenderImage>,
}

#[derive(Clone)]
pub struct ImageEntry {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    pub format: &'static str,
    pub tiles: Vec<Tile>,
    pub thumbnail: Arc<RenderImage>,
    pub thumb_w: u32,
    pub thumb_h: u32,
}

fn bgra_render_image(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return None;
    }
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = RgbaImage::from_raw(width, height, rgba)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
}

fn make_thumbnail(rgba: &RgbaImage) -> Option<(Arc<RenderImage>, u32, u32)> {
    let (width, height) = rgba.dimensions();
    let long = width.max(height).max(1);
    if long <= THUMB_EDGE {
        let image = bgra_render_image(width, height, rgba.as_raw().clone())?;
        return Some((image, width, height));
    }
    let scale = THUMB_EDGE as f32 / long as f32;
    let tw = ((width as f32 * scale).round() as u32).max(1);
    let th = ((height as f32 * scale).round() as u32).max(1);
    let thumb = thumbnail(rgba, tw, th);
    let image = bgra_render_image(tw, th, thumb.into_raw())?;
    Some((image, tw, th))
}

fn make_tiles(rgba: &RgbaImage) -> Vec<Tile> {
    let (width, height) = rgba.dimensions();
    let raw = rgba.as_raw();
    let mut tiles = Vec::new();
    let mut y = 0;
    while y < height {
        let mut x = 0;
        let th = TILE.min(height - y);
        while x < width {
            let tw = TILE.min(width - x);
            let mut tile = Vec::with_capacity((tw * th * 4) as usize);
            for row in 0..th {
                let start = (((y + row) * width + x) * 4) as usize;
                tile.extend_from_slice(&raw[start..start + tw as usize * 4]);
            }
            if let Some(image) = bgra_render_image(tw, th, tile) {
                tiles.push(Tile {
                    x,
                    y,
                    w: tw,
                    h: th,
                    image,
                });
            }
            x += TILE;
        }
        y += TILE;
    }
    tiles
}

fn load_one(path: &Path) -> Result<ImageEntry, String> {
    let decoded = image::open(path).map_err(|err| format!("decode: {err}"))?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    let has_alpha = rgba.as_raw().chunks_exact(4).any(|pixel| pixel[3] < 255);
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let format = match extension.as_str() {
        "jpg" | "jpeg" => "JPEG",
        "png" => "PNG",
        _ => "影像",
    };
    let (thumbnail, thumb_w, thumb_h) =
        make_thumbnail(&rgba).ok_or_else(|| "thumbnail failed".to_owned())?;
    let tiles = make_tiles(&rgba);
    if tiles.is_empty() {
        return Err("no tiles".to_owned());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Ok(ImageEntry {
        name,
        width,
        height,
        has_alpha,
        format,
        tiles,
        thumbnail,
        thumb_w,
        thumb_h,
    })
}

pub fn load_dir(dir: &Path) -> Vec<ImageEntry> {
    let read_dir = match std::fs::read_dir(dir) {
        Ok(read_dir) => read_dir,
        Err(err) => {
            log::warn!("cannot read image directory {}: {err}", dir.display());
            return Vec::new();
        }
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .filter(|path| {
            matches!(
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.to_ascii_lowercase())
                    .as_deref(),
                Some("jpg" | "jpeg" | "png")
            )
        })
        .collect();
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let mut entries = Vec::new();
    for path in paths {
        match load_one(&path) {
            Ok(entry) => {
                log::info!(
                    "loaded {} ({}x{}, alpha={}, {} tiles)",
                    entry.name,
                    entry.width,
                    entry.height,
                    entry.has_alpha,
                    entry.tiles.len()
                );
                entries.push(entry);
            }
            Err(err) => log::warn!("skipping {}: {err}", path.display()),
        }
    }
    entries
}
