//! Dev-only screenshot harness (`cargo xtask shot`).
//!
//! Compiled only in debug builds: `app/mod.rs` declares this module behind
//! `cfg(debug_assertions)`, and the viewer's field and calls carry the same
//! gate, so a release binary has no code path that reads these variables.
//! The environment variable names are a dev-tool contract, not a user one.

use std::path::PathBuf;

use crate::core::{Rect, Size};

/// The view to put on screen before the screenshot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Fit,
    Actual,
    Zoom2,
    Crop,
    Settings,
    Help,
}

impl View {
    pub fn parse(value: &str) -> Option<View> {
        match value {
            "fit" => Some(View::Fit),
            "actual" => Some(View::Actual),
            "zoom2" => Some(View::Zoom2),
            "crop" => Some(View::Crop),
            "settings" => Some(View::Settings),
            "help" => Some(View::Help),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            View::Fit => "fit",
            View::Actual => "actual",
            View::Zoom2 => "zoom2",
            View::Crop => "crop",
            View::Settings => "settings",
            View::Help => "help",
        }
    }
}

/// What the harness is asked for, parsed once at startup.
pub struct Config {
    pub view: View,
    pub out: PathBuf,
    pub crop: Option<Rect>,
    pub dump_layout: bool,
}

/// One thing to do at the end of the current frame.
pub enum Action {
    Shot,
    Dump,
    Close,
}

/// Wait for the first decoded image before the screenshot, so the shot shows
/// the picture rather than the loading state. Bounded: a corrupt or slow file
/// still yields a screenshot of the error/progress state.
const FIRST_SHOT_FRAME: u64 = 3;
const MAX_WAIT_FRAMES: u64 = 600;

pub struct State {
    config: Config,
    frames: u64,
    crop_pending: bool,
    wait_for_image: bool,
    shot_frame: Option<u64>,
}

impl State {
    /// `None` unless `IMAGE_VIEWER_SHOT` names an output path.
    pub fn from_env(has_image: bool) -> Option<State> {
        let out = PathBuf::from(std::env::var_os("IMAGE_VIEWER_SHOT")?);
        let view = std::env::var("IMAGE_VIEWER_START_VIEW")
            .ok()
            .and_then(|value| View::parse(&value))
            .unwrap_or(View::Fit);
        let crop = match std::env::var("IMAGE_VIEWER_CROP_RECT") {
            Ok(value) => match parse_rect(&value) {
                Some(rect) => Some(rect),
                None => {
                    eprintln!("capture: ignoring IMAGE_VIEWER_CROP_RECT={value:?} (want x,y,w,h)");
                    None
                }
            },
            Err(_) => None,
        };
        Some(State {
            crop_pending: view == View::Crop,
            wait_for_image: has_image,
            shot_frame: None,
            frames: 0,
            config: Config {
                view,
                out,
                crop,
                dump_layout: std::env::var_os("IMAGE_VIEWER_DUMP_LAYOUT").is_some(),
            },
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Enter crop mode once, with the requested rectangle clamped to the image.
    /// Returns `None` until that is possible (the image may still be loading).
    pub fn pending_crop(&mut self, display: Size) -> Option<Option<Rect>> {
        if !self.crop_pending {
            return None;
        }
        self.crop_pending = false;
        Some(self.config.crop.map(|rect| rect.clamped_to(display)))
    }

    /// Advance the frame counter and report what to do at the end of it.
    pub fn advance(&mut self, ctx: &egui::Context, image_ready: bool) -> Option<Action> {
        self.frames += 1;
        // The app idles when nothing changes; the harness needs frames to tick.
        ctx.request_repaint();
        let Some(shot) = self.shot_frame else {
            let ready = !self.crop_pending && (!self.wait_for_image || image_ready);
            if self.frames >= FIRST_SHOT_FRAME && (ready || self.frames >= MAX_WAIT_FRAMES) {
                self.shot_frame = Some(self.frames);
                return Some(Action::Shot);
            }
            return None;
        };
        if self.frames == shot + 1 && self.config.dump_layout {
            return Some(Action::Dump);
        }
        if self.frames >= shot + 3 {
            return Some(Action::Close);
        }
        None
    }
}

/// Save one RGBA screenshot to `path`. Called once, after the frame is drawn.
pub fn save(ctx: &egui::Context, path: PathBuf) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    ctx.request_screenshot(move |image| {
        let [width, height] = image.resolution();
        let mut rgba = Vec::with_capacity(image.pixels().len() * 4);
        for pixel in image.pixels() {
            rgba.extend_from_slice(&[pixel.r(), pixel.g(), pixel.b(), pixel.a()]);
        }
        match image::save_buffer(
            &path,
            &rgba,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        ) {
            Ok(()) => eprintln!("shot saved: {}", path.display()),
            Err(error) => eprintln!("shot failed: {}: {error}", path.display()),
        }
    });
}

fn parse_rect(value: &str) -> Option<Rect> {
    let parts: Vec<&str> = value.split(',').map(str::trim).collect();
    let [x, y, w, h] = parts.as_slice() else {
        return None;
    };
    let rect = Rect::new(
        x.parse().ok()?,
        y.parse().ok()?,
        w.parse().ok()?,
        h.parse().ok()?,
    );
    (rect.w > 0 && rect.h > 0).then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_names_round_trip() {
        for view in [
            View::Fit,
            View::Actual,
            View::Zoom2,
            View::Crop,
            View::Settings,
            View::Help,
        ] {
            assert_eq!(View::parse(view.name()), Some(view));
        }
        assert_eq!(View::parse("nope"), None);
    }

    #[test]
    fn crop_rects_parse() {
        assert_eq!(parse_rect("8,8,100,50"), Some(Rect::new(8, 8, 100, 50)));
        assert_eq!(
            parse_rect(" 8 , 8 , 100 , 50 "),
            Some(Rect::new(8, 8, 100, 50))
        );
        assert_eq!(parse_rect("8,8,100"), None);
        assert_eq!(parse_rect("a,b,c,d"), None);
        assert_eq!(parse_rect("8,8,0,10"), None);
    }
}
