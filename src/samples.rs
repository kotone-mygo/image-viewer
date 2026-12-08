use std::path::{Path, PathBuf};

use eframe::egui;

pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) thumb: Option<egui::TextureHandle>,
    pub(crate) dims: Option<[u32; 2]>,
}

const EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff"];

pub(crate) fn scan(dir: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_owned();
            if name.starts_with('.') {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !EXTS.contains(&ext.as_str()) {
                continue;
            }
            out.push(Entry {
                path: p,
                name,
                thumb: None,
                dims: None,
            });
        }
    }
    out.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    out
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("?")
        .to_owned()
}

pub(crate) fn load_image(
    path: &Path,
    max_side: u32,
) -> Result<([u32; 2], egui::ColorImage), String> {
    let mut img = image::open(path).map_err(|e| e.to_string())?;
    // The prototype has no pyramid/tiling: clamp to the GPU texture limit the
    // same way the real product's fit path would (issue #4/#5 own the real path).
    if img.width() > max_side || img.height() > max_side {
        img = img.resize(max_side, max_side, image::imageops::FilterType::Lanczos3);
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    Ok(([w, h], ci))
}

pub(crate) fn thumb(path: &Path, max: u32) -> Result<(egui::ColorImage, [u32; 2]), String> {
    let img = image::open(path).map_err(|e| e.to_string())?;
    let t = img.thumbnail(max, max);
    let (w, h) = (t.width(), t.height());
    let rgba = t.to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
    Ok((ci, [w, h]))
}

/// Case-insensitive natural sort: `IMG_9` sorts before `IMG_10`.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let a = a.to_lowercase();
    let b = b.to_lowercase();
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(ca), Some(cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied() {
                    if !c.is_ascii_digit() {
                        break;
                    }
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied() {
                    if !c.is_ascii_digit() {
                        break;
                    }
                    nb.push(c);
                    bi.next();
                }
                let va: u128 = na.parse().unwrap_or(0);
                let vb: u128 = nb.parse().unwrap_or(0);
                match va.cmp(&vb) {
                    std::cmp::Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(ca), Some(cb)) => {
                match ca.cmp(&cb) {
                    std::cmp::Ordering::Equal => {}
                    o => return o,
                }
                ai.next();
                bi.next();
            }
        }
    }
}
