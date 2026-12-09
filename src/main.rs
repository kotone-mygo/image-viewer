// Throwaway prototype for issue #6: toolbar / layout variants and mouse-complete
// viewer operations. Not product code: no tests, no persistence, minimal error handling.
#![allow(dead_code, unused_imports)]

mod canvas;
mod chrome;
mod samples;
mod settings;
mod theme;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;
use egui::{Color32, Rect, Vec2};

fn main() -> eframe::Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("samples"));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([820.0, 520.0])
            .with_title("影像檢視器 — 原型 (#6)"),
        ..Default::default()
    };
    eframe::run_native(
        "ui-prototype",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, dir)))),
    )
}

// ---------------------------------------------------------------- variants

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Preset {
    A,
    B,
    C,
}
impl Preset {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::A => "A 固定頂列＋左欄",
            Self::B => "B 精簡圖示＋膠卷",
            Self::C => "C 浮動邊緣＋抽屜",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToolbarStyle {
    Fixed,
    Compact,
    Floating,
}
impl ToolbarStyle {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Fixed => "固定頂列",
            Self::Compact => "精簡圖示列",
            Self::Floating => "浮動邊緣控制",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ListStyle {
    Rail,
    Filmstrip,
    Drawer,
}
impl ListStyle {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Rail => "左側固定縮圖欄",
            Self::Filmstrip => "底部膠卷",
            Self::Drawer => "覆蓋式抽屜",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Density {
    S,
    M,
    L,
}
impl Density {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::S => "S",
            Self::M => "M",
            Self::L => "L",
        }
    }
    pub(crate) fn px(self) -> f32 {
        match self {
            Self::S => 56.0,
            Self::M => 80.0,
            Self::L => 112.0,
        }
    }
    pub(crate) fn next(self) -> Self {
        match self {
            Self::S => Self::M,
            Self::M => Self::L,
            Self::L => Self::S,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Presentation {
    Icon,
    IconText,
    Text,
}
impl Presentation {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Icon => "短標籤",
            Self::IconText => "短標籤＋繁中",
            Self::Text => "只有繁中",
        }
    }
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Icon => Self::IconText,
            Self::IconText => Self::Text,
            Self::Text => Self::Icon,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FontScale {
    S,
    M,
    L,
}
impl FontScale {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::S => "12",
            Self::M => "14",
            Self::L => "16",
        }
    }
    pub(crate) fn px(self) -> f32 {
        match self {
            Self::S => 12.0,
            Self::M => 14.0,
            Self::L => 16.0,
        }
    }
}

// ---------------------------------------------------------------- edits

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct NormRect {
    pub(crate) x0: f32,
    pub(crate) y0: f32,
    pub(crate) x1: f32,
    pub(crate) y1: f32,
}
impl NormRect {
    pub(crate) const FULL: Self = Self {
        x0: 0.0,
        y0: 0.0,
        x1: 1.0,
        y1: 1.0,
    };
    pub(crate) fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub(crate) fn h(&self) -> f32 {
        self.y1 - self.y0
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Edits {
    pub(crate) rotation: u8,
    pub(crate) crop: Option<NormRect>,
}
impl Edits {
    /// Rotate by 90°. Crop coordinates live in the rotated (displayed) space,
    /// so they rotate with the image.
    pub(crate) fn rotate(&mut self, cw: bool) {
        self.rotation = (self.rotation + if cw { 1 } else { 3 }) % 4;
        if let Some(c) = self.crop {
            self.crop = Some(if cw {
                NormRect {
                    x0: 1.0 - c.y1,
                    y0: c.x0,
                    x1: 1.0 - c.y0,
                    y1: c.x1,
                }
            } else {
                NormRect {
                    x0: c.y0,
                    y0: 1.0 - c.x1,
                    x1: c.y1,
                    y1: 1.0 - c.x0,
                }
            });
        }
    }
}

pub(crate) struct Loaded {
    pub(crate) linear: egui::TextureHandle,
    pub(crate) nearest: egui::TextureHandle,
    pub(crate) dims: [u32; 2],
    pub(crate) name: String,
    pub(crate) format: String,
}

// ---------------------------------------------------------------- commands

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cmd {
    Open,
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    RotateCw,
    RotateCcw,
    Crop,
    Undo,
    SaveAs,
    Fullscreen,
    ToggleList,
    Help,
    Settings,
}

impl Cmd {
    pub(crate) const ALL: [Cmd; 16] = [
        Cmd::Open,
        Cmd::Prev,
        Cmd::Next,
        Cmd::ZoomIn,
        Cmd::ZoomOut,
        Cmd::Fit,
        Cmd::Actual,
        Cmd::RotateCw,
        Cmd::RotateCcw,
        Cmd::Crop,
        Cmd::Undo,
        Cmd::SaveAs,
        Cmd::Fullscreen,
        Cmd::ToggleList,
        Cmd::Help,
        Cmd::Settings,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Open => "開啟檔案",
            Self::Prev => "上一張",
            Self::Next => "下一張",
            Self::ZoomIn => "放大",
            Self::ZoomOut => "縮小",
            Self::Fit => "適合視窗",
            Self::Actual => "實際大小 100%",
            Self::RotateCw => "順時針旋轉",
            Self::RotateCcw => "逆時針旋轉",
            Self::Crop => "裁切",
            Self::Undo => "復原",
            Self::SaveAs => "另存新檔",
            Self::Fullscreen => "全螢幕",
            Self::ToggleList => "目錄清單",
            Self::Help => "快捷鍵說明",
            Self::Settings => "設定",
        }
    }

    /// Short ASCII label used by the dense presentations. Kept ASCII on purpose:
    /// icon glyphs are not guaranteed across the bundled fonts.
    pub(crate) fn short(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Prev => "<",
            Self::Next => ">",
            Self::ZoomIn => "+",
            Self::ZoomOut => "-",
            Self::Fit => "Fit",
            Self::Actual => "1:1",
            Self::RotateCw => "R>",
            Self::RotateCcw => "R<",
            Self::Crop => "Crop",
            Self::Undo => "Undo",
            Self::SaveAs => "Save",
            Self::Fullscreen => "Full",
            Self::ToggleList => "List",
            Self::Help => "?",
            Self::Settings => "Set",
        }
    }

    pub(crate) fn shortcut(self) -> &'static str {
        match self {
            Self::Open => "Ctrl+O",
            Self::Prev => "←",
            Self::Next => "→",
            Self::ZoomIn => "+",
            Self::ZoomOut => "-",
            Self::Fit => "0",
            Self::Actual => "1",
            Self::RotateCw => "R",
            Self::RotateCcw => "Shift+R",
            Self::Crop => "C",
            Self::Undo => "Ctrl+Z",
            Self::SaveAs => "Ctrl+Shift+S",
            Self::Fullscreen => "F11",
            Self::ToggleList => "Tab",
            Self::Help => "?",
            Self::Settings => "—",
        }
    }

    pub(crate) fn enabled(self, app: &App) -> bool {
        if app.crop_mode {
            // Crop is modal inside the canvas: the crop bar owns apply/cancel
            // and Enter/Esc, and no other command has a visible control.
            return false;
        }
        match self {
            Self::Prev | Self::Next => !app.entries.is_empty(),
            Self::ZoomIn
            | Self::ZoomOut
            | Self::Fit
            | Self::Actual
            | Self::RotateCw
            | Self::RotateCcw
            | Self::Crop => app.loaded.is_some() && !app.crop_mode,
            Self::Undo => !app.undo.is_empty() && !app.crop_mode,
            Self::SaveAs => app.loaded.is_some() && app.edits != Edits::default() && !app.crop_mode,
            _ => true,
        }
    }
}

// ---------------------------------------------------------------- app

pub(crate) struct App {
    pub(crate) dir: PathBuf,
    pub(crate) entries: Vec<samples::Entry>,
    pub(crate) current: Option<usize>,
    pub(crate) loaded: Option<Loaded>,
    pub(crate) edits: Edits,
    pub(crate) undo: Vec<Edits>,
    pub(crate) zoom: f32,
    pub(crate) fit_mode: bool,
    pub(crate) pan: Vec2,
    pub(crate) canvas_rect: Rect,
    pub(crate) ppp: f32,

    pub(crate) preset: Preset,
    pub(crate) toolbar_style: ToolbarStyle,
    pub(crate) list_style: ListStyle,
    pub(crate) density: Density,
    pub(crate) presentation: Presentation,
    pub(crate) font_scale: FontScale,
    pub(crate) applied_font: FontScale,
    pub(crate) show_list: bool,

    pub(crate) crop_mode: bool,
    pub(crate) crop_draft: Option<NormRect>,
    pub(crate) crop_ratio: CropRatio,
    pub(crate) crop_drag: Option<canvas::CropDrag>,

    pub(crate) cheat: bool,
    pub(crate) settings: bool,
    pub(crate) error: Option<String>,
    pub(crate) toast: Option<(String, f64)>,
    pub(crate) loading_until: f64,
    pub(crate) load_started: f64,
    pub(crate) now: f64,
    pub(crate) welcomed: bool,
    pub(crate) fullscreen: bool,

    pub(crate) pending_thumbs: VecDeque<usize>,
    pub(crate) open_rx: Option<Receiver<Option<PathBuf>>>,
    pub(crate) tex_seq: u64,
    pub(crate) max_tex_side: u32,
    pub(crate) auto_open: bool,
    pub(crate) auto_crop: bool,
    pub(crate) switcher_collapsed: bool,
    pub(crate) demo: bool,
    pub(crate) toggle_once: bool,
    pub(crate) persist: bool,
    pub(crate) last_saved: settings::Settings,
    pub(crate) screenshot: Option<(PathBuf, f64)>,
    pub(crate) shot_done: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CropRatio {
    Free,
    Original,
    OneOne,
    FourThree,
    SixteenNine,
}
impl CropRatio {
    pub(crate) const ALL: [CropRatio; 5] = [
        CropRatio::Free,
        CropRatio::Original,
        CropRatio::OneOne,
        CropRatio::FourThree,
        CropRatio::SixteenNine,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Free => "自由",
            Self::Original => "原圖",
            Self::OneOne => "1:1",
            Self::FourThree => "4:3",
            Self::SixteenNine => "16:9",
        }
    }
    /// Target width/height in *displayed image pixels*.
    pub(crate) fn ratio(self) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Original => None, // computed from the image
            Self::OneOne => Some(1.0),
            Self::FourThree => Some(4.0 / 3.0),
            Self::SixteenNine => Some(16.0 / 9.0),
        }
    }
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, dir: PathBuf) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        let prefs = settings::load();
        theme::apply_style(&cc.egui_ctx, prefs.font.px());
        let entries = samples::scan(&dir);
        let pending = (0..entries.len()).collect();
        let has_entries = !entries.is_empty();
        let mut app = Self {
            dir,
            entries,
            current: None,
            loaded: None,
            edits: Edits::default(),
            undo: Vec::new(),
            zoom: 1.0,
            fit_mode: true,
            pan: Vec2::ZERO,
            canvas_rect: Rect::ZERO,
            ppp: 1.0,
            preset: Preset::A,
            toolbar_style: prefs.toolbar,
            list_style: prefs.list,
            density: prefs.density,
            presentation: prefs.presentation,
            font_scale: prefs.font,
            applied_font: prefs.font,
            show_list: prefs.show_list,
            crop_mode: false,
            crop_draft: None,
            crop_ratio: CropRatio::Free,
            crop_drag: None,
            cheat: std::env::var("PROTO_CHEAT").is_ok(),
            settings: std::env::var("PROTO_SETTINGS").is_ok(),
            error: None,
            toast: None,
            loading_until: 0.0,
            load_started: 0.0,
            now: 0.0,
            welcomed: false,
            fullscreen: false,
            pending_thumbs: pending,
            open_rx: None,
            tex_seq: 0,
            max_tex_side: 2048,
            auto_open: std::env::var("PROTO_OPEN").is_ok() && has_entries,
            auto_crop: std::env::var("PROTO_CROP").is_ok(),
            switcher_collapsed: false,
            demo: std::env::var("PROTO_DEMO").is_ok(),
            toggle_once: std::env::var("PROTO_TOGGLE").is_ok(),
            persist: std::env::var("PROTO_SCREENSHOT").is_err()
                && std::env::var("PROTO_PRESET").is_err(),
            last_saved: prefs,

            screenshot: None,
            shot_done: false,
        };
        if let Ok(p) = std::env::var("PROTO_SCREENSHOT") {
            app.screenshot = Some((PathBuf::from(p), 2.5));
            // Screenshots normally skip the first-run toast; PROTO_TOAST keeps it
            // so the toast itself can be checked.
            app.welcomed = std::env::var("PROTO_TOAST").is_err();
        }
        if let Ok(v) = std::env::var("PROTO_PRESET") {
            app.preset = match v.to_ascii_uppercase().as_str() {
                "B" => Preset::B,
                "C" => Preset::C,
                _ => Preset::A,
            };
            app.set_preset();
        }
        app
    }

    pub(crate) fn show_toast(&mut self, text: impl Into<String>, secs: f64) {
        self.toast = Some((text.into(), self.now + secs));
    }

    /// Displayed (cropped + rotated) image size in pixels.
    pub(crate) fn disp_px(&self) -> Option<(u32, u32)> {
        let l = self.loaded.as_ref()?;
        let (mut w, mut h) = (l.dims[0], l.dims[1]);
        if self.edits.rotation % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        let c = self.edits.crop.unwrap_or(NormRect::FULL);
        Some((
            ((w as f32) * c.w()).round().max(1.0) as u32,
            ((h as f32) * c.h()).round().max(1.0) as u32,
        ))
    }

    fn pump_thumbnails(&mut self, ctx: &egui::Context) {
        if let Some(i) = self.pending_thumbs.pop_front() {
            if let Ok((img, dims)) = samples::thumb(&self.entries[i].path, 160) {
                let name = format!("thumb-{}-{}", i, self.tex_seq);
                self.tex_seq += 1;
                let handle = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
                self.entries[i].thumb = Some(handle);
                self.entries[i].dims = Some(dims);
            }
            ctx.request_repaint();
        }
    }

    fn poll_open_dialog(&mut self, ctx: &egui::Context) {
        let mut done = false;
        if let Some(rx) = &self.open_rx {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.open_path(ctx, path);
                    done = true;
                }
                Ok(None) | Err(TryRecvError::Disconnected) => done = true,
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(80)),
            }
        }
        if done {
            self.open_rx = None;
        }
    }

    pub(crate) fn spawn_open_dialog(&mut self) {
        if self.open_rx.is_some() {
            return;
        }
        let dir = self.dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let file = rfd::FileDialog::new().set_directory(dir).pick_file();
            let _ = tx.send(file);
        });
        self.open_rx = Some(rx);
    }

    pub(crate) fn select(&mut self, ctx: &egui::Context, i: usize) {
        if self.crop_mode || i >= self.entries.len() {
            return;
        }
        self.current = Some(i);
        let path = self.entries[i].path.clone();
        self.open_path(ctx, path);
    }

    pub(crate) fn step(&mut self, ctx: &egui::Context, delta: i32) {
        if self.entries.is_empty() {
            return;
        }
        let cur = self.current.unwrap_or(0) as i32;
        let next = (cur + delta).clamp(0, self.entries.len() as i32 - 1) as usize;
        if Some(next) != self.current || self.loaded.is_none() {
            self.select(ctx, next);
        }
    }

    pub(crate) fn open_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.crop_mode {
            // crop is modal: never swap the image out from under the draft
            return;
        }
        match samples::load_image(&path, self.max_tex_side) {
            Ok((raw, img)) => {
                self.tex_seq += 1;
                let linear = ctx.load_texture(
                    format!("texL-{}", self.tex_seq),
                    img.clone(),
                    egui::TextureOptions::LINEAR,
                );
                let nearest = ctx.load_texture(
                    format!("texN-{}", self.tex_seq),
                    img,
                    egui::TextureOptions::NEAREST,
                );
                let name = samples::file_name(&path);
                let format = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("?")
                    .to_uppercase();
                self.loaded = Some(Loaded {
                    linear,
                    nearest,
                    dims: raw,
                    name,
                    format,
                });
                self.edits = Edits::default();
                self.undo.clear();
                // Keep the fit/actual mode across images (consensus #14); only re-centre.
                self.pan = Vec2::ZERO;
                self.crop_mode = false;
                self.crop_draft = None;
                self.load_started = self.now;
                self.loading_until = self.now + 0.7;
                if let Some(i) = self.entries.iter().position(|e| e.path == path) {
                    self.current = Some(i);
                }
            }
            Err(e) => {
                let name = samples::file_name(&path);
                self.error = Some(format!("{name}：{e}"));
            }
        }
    }

    pub(crate) fn exec(&mut self, ctx: &egui::Context, cmd: Cmd) {
        if !cmd.enabled(self) {
            return;
        }
        match cmd {
            Cmd::Open => self.spawn_open_dialog(),
            Cmd::Prev => self.step(ctx, -1),
            Cmd::Next => self.step(ctx, 1),
            Cmd::ZoomIn => canvas::zoom_by(self, 1.25),
            Cmd::ZoomOut => canvas::zoom_by(self, 0.8),
            Cmd::Fit => {
                self.fit_mode = true;
            }
            Cmd::Actual => {
                self.fit_mode = false;
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
            }
            Cmd::RotateCw => {
                self.undo.push(self.edits);
                self.edits.rotate(true);
            }
            Cmd::RotateCcw => {
                self.undo.push(self.edits);
                self.edits.rotate(false);
            }
            Cmd::Crop => {
                self.crop_mode = true;
                self.crop_draft = None;
                self.crop_ratio = CropRatio::Free;
                self.crop_drag = None;
                // Cropping always starts from a whole, fitted image so the
                // selection never starts off-screen at high zoom.
                self.fit_mode = true;
                self.pan = Vec2::ZERO;
            }
            Cmd::Undo => {
                if let Some(prev) = self.undo.pop() {
                    self.edits = prev;
                }
            }
            Cmd::SaveAs => {
                self.show_toast("原型：另存新檔只驗證按鈕狀態，不寫檔", 3.0);
            }
            Cmd::Fullscreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            Cmd::ToggleList => self.show_list = !self.show_list,
            Cmd::Help => self.cheat = !self.cheat,
            Cmd::Settings => self.settings = !self.settings,
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let crop_modal = self.crop_mode;
        let mut cmds: Vec<Cmd> = Vec::new();
        let (esc, enter) = ctx.input_mut(|i| {
            let esc = i.key_pressed(egui::Key::Escape);
            let enter = i.key_pressed(egui::Key::Enter);
            if typing || crop_modal {
                return (esc, enter);
            }
            use egui::{Key, Modifiers};
            if i.consume_key(Modifiers::NONE, Key::Tab) {
                cmds.push(Cmd::ToggleList);
            }
            if i.key_pressed(Key::Questionmark) {
                cmds.push(Cmd::Help);
            }
            if i.modifiers.command && i.key_pressed(Key::O) {
                cmds.push(Cmd::Open);
            }
            if i.modifiers.command && i.key_pressed(Key::Z) {
                cmds.push(Cmd::Undo);
            }
            if i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::S) {
                cmds.push(Cmd::SaveAs);
            }
            if i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::PageUp) {
                cmds.push(Cmd::Prev);
            }
            if i.key_pressed(Key::ArrowRight) || i.key_pressed(Key::PageDown) {
                cmds.push(Cmd::Next);
            }
            if i.modifiers.is_none() {
                if i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals) {
                    cmds.push(Cmd::ZoomIn);
                }
                if i.key_pressed(Key::Minus) {
                    cmds.push(Cmd::ZoomOut);
                }
                if i.key_pressed(Key::Num0) {
                    cmds.push(Cmd::Fit);
                }
                if i.key_pressed(Key::Num1) {
                    cmds.push(Cmd::Actual);
                }
                if i.key_pressed(Key::C) {
                    cmds.push(Cmd::Crop);
                }
                if i.key_pressed(Key::R) {
                    cmds.push(Cmd::RotateCw);
                }
                if i.key_pressed(Key::F11) {
                    cmds.push(Cmd::Fullscreen);
                }
            }
            if i.modifiers.shift && i.key_pressed(Key::R) {
                cmds.push(Cmd::RotateCcw);
            }
            (esc, enter)
        });

        if !typing {
            let (alt, k1, k2, k3, kt, kl) = ctx.input(|i| {
                (
                    i.modifiers.alt,
                    i.key_pressed(egui::Key::Num1),
                    i.key_pressed(egui::Key::Num2),
                    i.key_pressed(egui::Key::Num3),
                    i.key_pressed(egui::Key::T),
                    i.key_pressed(egui::Key::L),
                )
            });
            if alt {
                if k1 {
                    self.preset = Preset::A;
                    self.set_preset();
                }
                if k2 {
                    self.preset = Preset::B;
                    self.set_preset();
                }
                if k3 {
                    self.preset = Preset::C;
                    self.set_preset();
                }
                if kt {
                    self.toolbar_style = match self.toolbar_style {
                        ToolbarStyle::Fixed => ToolbarStyle::Compact,
                        ToolbarStyle::Compact => ToolbarStyle::Floating,
                        ToolbarStyle::Floating => ToolbarStyle::Fixed,
                    };
                }
                if kl {
                    self.list_style = match self.list_style {
                        ListStyle::Rail => ListStyle::Filmstrip,
                        ListStyle::Filmstrip => ListStyle::Drawer,
                        ListStyle::Drawer => ListStyle::Rail,
                    };
                }
            }
        }

        if esc {
            if self.crop_mode {
                self.cancel_crop();
            } else {
                self.cheat = false;
                self.settings = false;
            }
        }
        if enter && self.crop_mode && !typing {
            self.apply_crop();
        }
        for c in cmds {
            self.exec(ctx, c);
        }
    }

    pub(crate) fn set_preset(&mut self) {
        match self.preset {
            Preset::A => {
                self.toolbar_style = ToolbarStyle::Fixed;
                self.list_style = ListStyle::Rail;
            }
            Preset::B => {
                self.toolbar_style = ToolbarStyle::Compact;
                self.list_style = ListStyle::Filmstrip;
            }
            Preset::C => {
                self.toolbar_style = ToolbarStyle::Floating;
                self.list_style = ListStyle::Drawer;
            }
        }
    }

    pub(crate) fn cancel_crop(&mut self) {
        self.crop_mode = false;
        self.crop_draft = None;
        self.crop_drag = None;
    }

    pub(crate) fn apply_crop(&mut self) {
        let Some(draft) = self.crop_draft else {
            self.show_toast("先在畫面上拖曳選取裁切範圍", 2.5);
            return;
        };
        self.undo.push(self.edits);
        self.edits.crop = Some(match self.edits.crop {
            Some(old) => NormRect {
                x0: old.x0 + draft.x0 * old.w(),
                y0: old.y0 + draft.y0 * old.h(),
                x1: old.x0 + draft.x1 * old.w(),
                y1: old.y0 + draft.y1 * old.h(),
            },
            None => draft,
        });
        self.crop_mode = false;
        self.crop_draft = None;
        self.crop_drag = None;
        self.show_toast("已套用裁切（非破壞性；另存新檔在原型中不寫檔）", 3.0);
    }

    pub(crate) fn apply_settings(&mut self, s: settings::Settings) {
        self.toolbar_style = s.toolbar;
        self.list_style = s.list;
        self.density = s.density;
        self.presentation = s.presentation;
        self.font_scale = s.font;
        self.show_list = s.show_list;
    }

    pub(crate) fn current_settings(&self) -> settings::Settings {
        settings::Settings {
            toolbar: self.toolbar_style,
            list: self.list_style,
            density: self.density,
            presentation: self.presentation,
            font: self.font_scale,
            show_list: self.show_list,
        }
    }

    fn handle_dropped(&mut self, ctx: &egui::Context) {
        if self.crop_mode {
            return;
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            self.open_path(ctx, path);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.now = ctx.input(|i| i.time);
        if !self.welcomed && self.now > 0.0 {
            self.welcomed = true;
            let mut msg =
                String::from("原型：Alt+1/2/3 切換 preset，Alt+T／Alt+L 換樣式，? 看快捷鍵");
            if std::env::var("WAYLAND_DISPLAY").is_ok() {
                msg.push_str("；此環境不支援拖放，請用「開啟檔案」或命令列參數");
            }
            self.show_toast(msg, 8.0);
        }
        self.max_tex_side = ctx.input(|i| i.max_texture_side as u32).max(64);
        if self.auto_open && self.now > 0.0 {
            self.auto_open = false;
            if !self.entries.is_empty() {
                self.select(&ctx, 0);
            }
        }
        if self.demo && self.loaded.is_some() {
            self.demo = false;
            self.exec(&ctx, Cmd::RotateCw);
            self.crop_mode = true;
            self.crop_draft = Some(NormRect {
                x0: 0.25,
                y0: 0.2,
                x1: 0.75,
                y1: 0.8,
            });
            self.apply_crop();
        }
        if self.toggle_once && self.now > 0.0 {
            self.toggle_once = false;
            self.density = Density::L;
        }
        if self.auto_crop && self.loaded.is_some() {
            self.auto_crop = false;
            self.exec(&ctx, Cmd::Crop);
        }
        if self.font_scale != self.applied_font {
            theme::apply_style(&ctx, self.font_scale.px());
            self.applied_font = self.font_scale;
        }
        self.pump_thumbnails(&ctx);
        self.poll_open_dialog(&ctx);
        self.handle_dropped(&ctx);
        self.handle_keys(&ctx);

        // bottom-most first: status, then filmstrip stacks above it
        egui::Panel::bottom("status")
            .exact_size(26.0)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(theme::PANEL))
            .show(ui, |ui| self.status_bar(ui));

        if self.list_style == ListStyle::Filmstrip && self.show_list {
            egui::Panel::bottom("filmstrip")
                .exact_size(self.density.px() + 40.0)
                .show_separator_line(false)
                .frame(egui::Frame::NONE.fill(theme::PANEL))
                .show(ui, |ui| {
                    ui.add_enabled_ui(!self.crop_mode, |ui| self.filmstrip(ui));
                });
        }

        if self.list_style == ListStyle::Rail && self.show_list {
            egui::Panel::left("rail")
                .exact_size(228.0)
                .resizable(false)
                .show_separator_line(true)
                .frame(egui::Frame::NONE.fill(theme::PANEL))
                .show(ui, |ui| {
                    ui.add_enabled_ui(!self.crop_mode, |ui| self.rail(ui));
                });
        }

        if self.crop_mode && self.toolbar_style != ToolbarStyle::Floating {
            egui::Panel::top("cropbar")
                .exact_size(52.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::NONE
                        .fill(theme::PANEL)
                        .inner_margin(egui::Margin::symmetric(8, 6)),
                )
                .show(ui, |ui| self.crop_bar(ui));
        } else {
            match self.toolbar_style {
                ToolbarStyle::Fixed => {
                    egui::Panel::top("toolbar")
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::NONE
                                .fill(theme::PANEL)
                                .inner_margin(egui::Margin::symmetric(6, 4)),
                        )
                        .show(ui, |ui| self.toolbar_fixed(ui));
                }
                ToolbarStyle::Compact => {
                    egui::Panel::top("toolbar")
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::NONE
                                .fill(theme::PANEL)
                                .inner_margin(egui::Margin::symmetric(6, 4)),
                        )
                        .show(ui, |ui| self.toolbar_compact(ui));
                }
                ToolbarStyle::Floating => {}
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::BG))
            .show(ui, |ui| self.canvas(&ctx, ui));

        if !self.crop_mode && self.toolbar_style == ToolbarStyle::Floating {
            self.floating_toolbar(&ctx);
        }
        if self.crop_mode && self.toolbar_style == ToolbarStyle::Floating {
            self.floating_crop_bar(&ctx);
        }
        if self.list_style == ListStyle::Drawer && self.show_list {
            self.drawer(&ctx);
        }
        self.switcher(&ctx);
        self.error_banner(&ctx);
        self.toast_area(&ctx);
        self.cheat_sheet(&ctx);
        self.settings_window(&ctx);

        if let Some((path, at)) = self.screenshot.clone() {
            if !self.shot_done && self.now >= at {
                self.shot_done = true;
                let path2 = path.clone();
                let ctx2 = ctx.clone();
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.resolution();
                    let buf = image.as_raw().to_vec();
                    let _ = image::save_buffer(
                        &path2,
                        &buf,
                        w as u32,
                        h as u32,
                        image::ColorType::Rgba8,
                    );
                    ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            }
        }

        if self.loading_until > self.now || self.toast.is_some() || !self.pending_thumbs.is_empty()
        {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.screenshot.is_some() && !self.shot_done {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Any layout change (settings window or prototype switcher) is persisted
        // so the next start comes back to the same layout.
        let current = self.current_settings();
        if current != self.last_saved {
            self.last_saved = current;
            if self.persist {
                settings::save(&current);
            }
        }
    }
}
