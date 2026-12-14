//! eframe application: state machine, layout, crop overlay and dialogs
//! (spec §5, §6.2).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Rect as ERect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

#[cfg(debug_assertions)]
use super::capture;
use super::engine::Engine;
use crate::core::{
    display_size, Command, CommandContext, Edit, EditHistory, EncodeOptions, Event, Format,
    Generation, Rect, Size, SourceMeta, ThumbKey, TileKey, UiMode, ViewRequest, ViewerError,
};
use crate::render;
use crate::settings::{self, Config, Density, ListPosition, Paths, Presentation, State, Toolbar};
use crate::ui::{strings, theme};

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 16.0;
const RESIZE_DEBOUNCE: Duration = Duration::from_millis(100);
const CONFIG_DEBOUNCE: Duration = Duration::from_millis(500);
const STATE_DEBOUNCE: Duration = Duration::from_secs(1);
/// Focus rescan throttle (spec v1.2 §5.3).
const FOCUS_SCAN_THROTTLE: Duration = Duration::from_secs(60);
const STATUS_TTL: Duration = Duration::from_secs(5);
const VIEW_RETRY: Duration = Duration::from_millis(150);
const RENDER_DEBOUNCE: Duration = Duration::from_millis(100);
const THUMB_RETRY: Duration = Duration::from_millis(500);
const DRAWER_WIDTH: f32 = 430.0;
const DRAWER_MAX_HEIGHT: f32 = 520.0;
const RAIL_WIDTH: f32 = 228.0;
const STATUS_HEIGHT: f32 = 26.0;
const CROP_BAR_HEIGHT: f32 = 52.0;
const CHECKER: f32 = 16.0;
const MAX_TILE_BYTES: usize = render::VRAM_BUDGET;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zoom {
    Fit,
    Custom(f32),
}

#[derive(Clone, PartialEq, Debug)]
enum ViewSig {
    Decode { target: Size },
    Tiles { rect: Rect, scale: u32, frame: u32 },
    Render { target: Size },
}

#[derive(Clone)]
enum PendingAction {
    Navigate(PathBuf),
    Close,
}

struct Banner {
    first: String,
    second: Option<String>,
}

struct StatusMsg {
    text: String,
    until: Instant,
    accent: bool,
}

enum Dialog {
    Open(Receiver<Option<PathBuf>>),
    Folder(Receiver<Option<PathBuf>>),
    Save(Receiver<Option<PathBuf>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogKind {
    Open,
    Folder,
    Save,
}

#[derive(Clone)]
enum Modal {
    Settings,
    Help,
    ConfirmUnsaved(PendingAction),
    ConfirmOverwrite {
        target: PathBuf,
        encode: EncodeOptions,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CropRatio {
    Free,
    Original,
    Square,
    FourThree,
    SixteenNine,
}

impl CropRatio {
    fn label(self) -> &'static str {
        match self {
            CropRatio::Free => strings::RATIO_FREE,
            CropRatio::Original => strings::RATIO_ORIGINAL,
            CropRatio::Square => strings::RATIO_SQUARE,
            CropRatio::FourThree => strings::RATIO_4_3,
            CropRatio::SixteenNine => strings::RATIO_16_9,
        }
    }

    fn value(self, original: Size) -> Option<f32> {
        match self {
            CropRatio::Free => None,
            CropRatio::Original => Some(original.w as f32 / original.h.max(1) as f32),
            CropRatio::Square => Some(1.0),
            CropRatio::FourThree => Some(4.0 / 3.0),
            CropRatio::SixteenNine => Some(16.0 / 9.0),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handle {
    TL,
    T,
    TR,
    R,
    BR,
    B,
    BL,
    L,
    Move,
    New,
}

struct CropDrag {
    handle: Handle,
    start_rect: Option<Rect>,
    start: (f32, f32),
    moved: bool,
}

struct CropState {
    rect: Option<Rect>,
    ratio: CropRatio,
    original: Size,
    drag: Option<CropDrag>,
}

impl CropState {
    fn new(display: Size) -> CropState {
        CropState {
            rect: None,
            ratio: CropRatio::Free,
            original: display,
            drag: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum ThumbState {
    Idle,
    Requested(Instant),
    Ready,
    Failed(String),
}

struct EntryUi {
    path: PathBuf,
    name: String,
    format: Option<Format>,
    thumb: Option<egui::TextureHandle>,
    thumb_size: Size,
    key: Option<ThumbKey>,
    state: ThumbState,
    fade_start: Option<Instant>,
}

impl EntryUi {
    fn new(path: PathBuf, name: String, format: Option<Format>) -> EntryUi {
        EntryUi {
            path,
            name,
            format,
            thumb: None,
            thumb_size: Size::default(),
            key: None,
            state: ThumbState::Idle,
            fade_start: None,
        }
    }
}

pub struct ViewerApp {
    engine: Engine,
    paths: Paths,
    config: Config,
    state: State,
    applied_font: u32,
    config_dirty_at: Option<Instant>,
    /// `state.toml` is written after a short idle instead of on every open
    /// (spec v1.2 §3.8); navigation must not cause disk writes.
    state_dirty_at: Option<Instant>,

    gen: Generation,
    meta: Option<SourceMeta>,
    source: Option<PathBuf>,
    pending_source: Option<PathBuf>,
    history: EditHistory,
    snapshot: EditHistory,
    zoom: Zoom,
    pan: Vec2,
    display_tex: Option<egui::TextureHandle>,
    display_tex_size: Size,
    display_tex_sig: Option<ViewSig>,
    tiles: HashMap<TileKey, (egui::TextureHandle, usize)>,
    tile_order: VecDeque<TileKey>,
    tile_bytes: usize,
    /// The canvas is currently drawing 512² tiles rather than one texture.
    tiling: bool,
    /// Target size of a tiled scalable render (SVG / PDF above the adapter
    /// texture limit, spec §3.4).
    scalable_tiles: Option<Size>,
    max_texture: usize,
    pending_fit: Option<ViewSig>,
    render_due: Option<(ViewSig, Instant)>,

    dir: Option<PathBuf>,
    entries: Vec<EntryUi>,
    selected: Option<PathBuf>,
    open_first_after_scan: bool,
    failed_entries: HashSet<PathBuf>,
    scan_seen: HashSet<PathBuf>,
    scan_started: bool,
    thumb_cache_warned: bool,
    last_focused: bool,
    rescan_at: Option<Instant>,
    last_scan: Option<Instant>,

    crop: Option<CropState>,
    modal: Option<Modal>,
    dialog: Option<Dialog>,
    pending_action: Option<PendingAction>,
    pending_close: bool,
    saving: bool,
    reopening_save: Option<PathBuf>,
    saved_path: Option<PathBuf>,
    saving_target: Option<PathBuf>,

    previews: HashMap<PathBuf, (egui::TextureHandle, Size)>,
    preview_viewport: Size,
    prefetch_requested: HashSet<PathBuf>,
    last_activity: Instant,
    banner: Option<Banner>,
    status: Option<StatusMsg>,
    loading_since: Option<Instant>,
    last_sig: Option<ViewSig>,
    last_request_at: Option<Instant>,
    last_canvas: Option<Size>,
    resize_at: Option<Instant>,
    scroll_to_selection: bool,

    playing: bool,
    anim_index: u32,
    anim_next: Option<Instant>,
    anim_requested: bool,
    anim_request_at: Instant,

    wayland: bool,
    fullscreen: bool,
    title: String,
    canvas_rect: ERect,
    toolbar_height: f32,
    log_path: PathBuf,
    cache_path: PathBuf,

    #[cfg(debug_assertions)]
    capture: Option<capture::State>,
}

impl ViewerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        paths: Paths,
        config: Config,
        state: State,
        initial: Option<PathBuf>,
    ) -> ViewerApp {
        theme::install_fonts(&cc.egui_ctx);
        theme::apply_style(&cc.egui_ctx, config.ui.font_size);
        let max_texture = cc
            .wgpu_render_state
            .as_ref()
            .map(|rs| rs.device.limits().max_texture_dimension_2d as usize)
            .unwrap_or(8192);
        if let Some(state_wgpu) = &cc.wgpu_render_state {
            let info = state_wgpu.adapter.get_info();
            tracing::info!(
                adapter = %info.name,
                wgpu_backend = ?info.backend,
                texture_limit = max_texture,
                "wgpu adapter"
            );
        }
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let log_path = paths.latest_log();
        let cache_path = paths.thumbnail_dir();
        let mut app = ViewerApp {
            engine: Engine::new(paths.clone()),
            paths,
            config,
            state,
            applied_font: 14,
            config_dirty_at: None,
            state_dirty_at: None,
            gen: 0,
            meta: None,
            source: None,
            pending_source: None,
            history: EditHistory::new(),
            snapshot: EditHistory::new(),
            zoom: Zoom::Fit,
            pan: Vec2::ZERO,
            display_tex: None,
            display_tex_size: Size::default(),
            display_tex_sig: None,
            tiles: HashMap::new(),
            tile_order: VecDeque::new(),
            tile_bytes: 0,
            tiling: false,
            scalable_tiles: None,
            max_texture,
            pending_fit: None,
            render_due: None,
            dir: None,
            entries: Vec::new(),
            selected: None,
            open_first_after_scan: false,
            failed_entries: HashSet::new(),
            scan_seen: HashSet::new(),
            scan_started: false,
            thumb_cache_warned: false,
            last_focused: false,
            rescan_at: None,
            last_scan: None,
            crop: None,
            modal: None,
            dialog: None,
            pending_action: None,
            pending_close: false,
            saving: false,
            reopening_save: None,
            saved_path: None,
            saving_target: None,
            previews: HashMap::new(),
            preview_viewport: Size::default(),
            prefetch_requested: HashSet::new(),
            last_activity: Instant::now(),
            banner: None,
            status: None,
            loading_since: None,
            last_sig: None,
            last_request_at: None,
            last_canvas: None,
            resize_at: None,
            scroll_to_selection: false,
            playing: false,
            anim_index: 0,
            anim_next: None,
            anim_requested: false,
            anim_request_at: Instant::now(),
            wayland,
            fullscreen: false,
            title: String::new(),
            canvas_rect: ERect::NOTHING,
            toolbar_height: 36.0,
            log_path,
            cache_path,
            #[cfg(debug_assertions)]
            capture: None,
        };
        app.applied_font = app.config.ui.font_size;
        app.engine.set_max_texture(app.max_texture as u32);
        app.engine.set_show_hidden(app.config.ui.show_hidden);
        {
            let ctx = cc.egui_ctx.clone();
            app.engine.set_wake(move || ctx.request_repaint());
        }
        #[cfg(debug_assertions)]
        let has_initial = initial.is_some();
        if let Some(path) = initial {
            app.selected = Some(path.clone());
            if path.is_dir() {
                app.begin_dir(path);
            } else {
                app.begin_open(path);
            }
        }
        #[cfg(debug_assertions)]
        {
            app.capture = capture::State::from_env(has_initial);
            app.capture_startup();
        }
        app
    }

    // -------------------------------------------------------------- lifecycle

    #[cfg(debug_assertions)]
    fn capture_startup(&mut self) {
        let Some(view) = self.capture.as_ref().map(|capture| capture.config().view) else {
            return;
        };
        match view {
            capture::View::Actual => self.zoom = Zoom::Custom(1.0),
            capture::View::Zoom2 => self.zoom = Zoom::Custom(2.0),
            capture::View::Settings => self.modal = Some(Modal::Settings),
            capture::View::Help => self.modal = Some(Modal::Help),
            capture::View::Fit | capture::View::Crop => {}
        }
    }

    /// Enter crop mode once the image is available; `--view crop` only draws
    /// the crop UI after the source opens.
    #[cfg(debug_assertions)]
    fn capture_prepare(&mut self) {
        let Some(display) = self.display_size() else {
            return;
        };
        let Some(rect) = self
            .capture
            .as_mut()
            .and_then(|capture| capture.pending_crop(display))
        else {
            return;
        };
        self.enter_crop();
        if let (Some(rect), Some(crop)) = (rect, self.crop.as_mut()) {
            crop.rect = Some(rect);
        }
    }

    #[cfg(debug_assertions)]
    fn capture_after_draw(&mut self, ctx: &egui::Context) {
        // Meta arrives before pixels: wait for the fit texture or the first
        // tiles, so the shot shows the picture rather than a checkerboard.
        let image_ready = self.display_tex.is_some() || !self.tiles.is_empty();
        let action = self
            .capture
            .as_mut()
            .and_then(|capture| capture.advance(ctx, image_ready));
        match action {
            Some(capture::Action::Shot) => {
                if let Some(path) = self
                    .capture
                    .as_ref()
                    .map(|capture| capture.config().out.clone())
                {
                    capture::save(ctx, path);
                }
            }
            Some(capture::Action::Dump) => eprintln!("layout: {}", self.capture_layout()),
            Some(capture::Action::Close) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            None => {}
        }
    }

    #[cfg(debug_assertions)]
    fn capture_layout(&self) -> String {
        let canvas = self.canvas_rect;
        let view = self
            .capture
            .as_ref()
            .map(|capture| capture.config().view.name())
            .unwrap_or("?");
        let window = self
            .last_canvas
            .map(|size| format!("{}x{}", size.w, size.h))
            .unwrap_or_else(|| "?".to_owned());
        let display = self
            .display_size()
            .map(|size| format!("{}x{}", size.w, size.h))
            .unwrap_or_else(|| "none".to_owned());
        format!(
            "view={view} window={window} canvas={:.0}x{:.0} toolbar={:.0} display={display} entries={} mode={:?}",
            canvas.width(),
            canvas.height(),
            self.toolbar_height,
            self.entries.len(),
            self.mode()
        )
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let title = match (&self.source, self.meta.is_some()) {
            (Some(path), true) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let dirty = self.history.is_dirty(&self.snapshot);
                format!(
                    "{}{} — {}",
                    if dirty { "*" } else { "" },
                    name,
                    strings::APP_TITLE
                )
            }
            _ => strings::APP_TITLE.to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn dirty(&self) -> bool {
        self.meta
            .as_ref()
            .is_some_and(|_| self.history.is_dirty(&self.snapshot))
    }

    fn busy(&self) -> bool {
        self.saving || self.dialog.is_some()
    }

    fn mode(&self) -> UiMode {
        if self.modal.is_some() {
            UiMode::Modal
        } else if self.busy() {
            UiMode::Busy
        } else if self.crop.is_some() {
            UiMode::Crop
        } else if self.meta.is_some() {
            UiMode::View
        } else {
            UiMode::Empty
        }
    }

    fn display_size(&self) -> Option<Size> {
        let meta = self.meta.as_ref()?;
        Some(display_size(
            meta.size,
            meta.orientation,
            self.history.applied(),
        ))
    }

    fn list_index(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.entries.iter().position(|e| &e.path == selected)
    }

    fn command_ctx(&self) -> CommandContext {
        let meta = self.meta.as_ref();
        let display = self.display_size();
        CommandContext {
            mode: self.mode(),
            editable_still: meta.is_some_and(|m| m.capabilities.editable && m.frame_count == 1),
            has_history: !self.history.is_empty(),
            is_animation: meta.is_some_and(|m| m.capabilities.animation),
            multi_page: meta.is_some_and(|m| m.capabilities.multi_page),
            page: meta.map_or(0, |m| m.page),
            frame_count: meta.map_or(1, |m| m.frame_count),
            list_len: self.entries.len(),
            list_index: self.list_index(),
            image_is_1x1: display.is_some_and(|s| s.w == 1 && s.h == 1),
        }
    }

    // -------------------------------------------------------------- events

    fn poll_engine(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let events = self.engine.poll();
        for event in events {
            match event {
                Event::Opened { gen, meta } => {
                    if gen != self.gen {
                        continue;
                    }
                    let path = self.pending_source.take().or_else(|| self.selected.clone());
                    self.apply_opened(ctx, path, meta, now);
                }
                Event::PageChanged { gen, meta } => {
                    if gen != self.gen {
                        continue;
                    }
                    self.engine.reset_edits(gen, meta.size, meta.orientation);
                    self.pending_source = None;
                    self.meta = Some(meta);
                    self.pan = Vec2::ZERO;
                    self.tiles.clear();
                    self.tile_bytes = 0;
                    self.tile_order.clear();
                    self.tiling = false;
                    self.scalable_tiles = None;
                    self.history.clear();
                    self.snapshot.clear();
                    self.display_tex_sig = None;
                    self.pending_fit = None;
                    self.render_due = None;
                    self.last_sig = None;
                    self.banner = None;
                    self.loading_since = Some(now);
                }
                Event::DisplayReady { gen, pixels, size } => {
                    if gen != self.gen {
                        continue;
                    }
                    if let Some(tex) = upload(ctx, "display", &pixels, size, true) {
                        self.display_tex = Some(tex);
                        self.display_tex_size = size;
                        self.display_tex_sig = self.pending_fit.take();
                    }
                    self.loading_since = None;
                }
                Event::TileReady { gen, key, pixels } => {
                    if gen != self.gen {
                        continue;
                    }
                    let tile_size = match self.scalable_tiles {
                        Some(target) => render::tile_pixel_size(target, key),
                        None => {
                            render::tile_pixel_size(self.display_size().unwrap_or_default(), key)
                        }
                    };
                    let (w, h) = (tile_size.w, tile_size.h);
                    if let Some(tex) = upload(
                        ctx,
                        &format!("tile-{}-{}", key.x, key.y),
                        &pixels,
                        Size::new(w, h),
                        self.zoom_value_now() < 1.0,
                    ) {
                        let bytes = w as usize * h as usize * 4;
                        self.tile_bytes = self.tile_bytes.saturating_add(bytes);
                        if let Some((old, old_bytes)) = self.tiles.insert(key, (tex, bytes)) {
                            self.tile_bytes = self.tile_bytes.saturating_sub(old_bytes);
                            drop(old);
                        }
                        self.tile_order.push_back(key);
                    }
                }
                Event::PreloadReady {
                    gen,
                    path,
                    pixels,
                    size,
                } => {
                    if gen != self.gen {
                        continue;
                    }
                    if let Some(tex) = upload(
                        ctx,
                        &format!("preload-{}", path.display()),
                        &pixels,
                        size,
                        true,
                    ) {
                        if self.previews.len() >= 2 {
                            self.previews.clear();
                        }
                        self.previews.insert(path, (tex, size));
                    }
                }
                Event::FrameReady { gen, index, pixels } => {
                    if gen != self.gen {
                        continue;
                    }
                    self.anim_requested = false;
                    if !self.playing {
                        continue;
                    }
                    self.anim_index = index;
                    let target = self.pending_fit_target();
                    if let Some(target) = target {
                        if pixels.len() == target.area() as usize * 4 {
                            if let Some(tex) = upload(ctx, "display", &pixels, target, true) {
                                self.display_tex = Some(tex);
                                self.display_tex_size = target;
                            }
                        }
                    }
                    if self.tiling {
                        self.tiles.clear();
                        self.tile_bytes = 0;
                        self.tile_order.clear();
                        self.last_sig = None;
                    }
                    self.schedule_next_frame(now);
                }
                Event::ThumbReady {
                    gen,
                    key,
                    pixels,
                    size,
                } => {
                    if gen != self.gen {
                        continue;
                    }
                    let Some(entry) = self.entries.iter_mut().find(|e| e.path == key.path) else {
                        continue;
                    };
                    if let Some(tex) = upload(
                        ctx,
                        &format!("thumb-{}", key.path.display()),
                        &pixels,
                        size,
                        true,
                    ) {
                        entry.thumb = Some(tex);
                        entry.thumb_size = size;
                        entry.key = Some(key);
                        entry.state = ThumbState::Ready;
                        entry.fade_start = Some(now);
                    }
                }
                Event::ThumbFailed { gen, key, error } => {
                    if gen != self.gen {
                        continue;
                    }
                    if let Some(entry) = self.entries.iter_mut().find(|e| e.path == key.path) {
                        entry.state = ThumbState::Failed(thumb_reason(&error));
                    }
                }
                Event::DirScanned { entries, .. } => {
                    if entries.is_empty() {
                        // Start of a scan; keep the old list until results
                        // arrive and prune unseen paths at DirScanFinished.
                        self.scan_seen.clear();
                        self.scan_started = true;
                    } else {
                        for entry in &entries {
                            self.scan_seen.insert(entry.path.clone());
                        }
                        self.extend_entries(entries);
                    }
                }
                Event::DirScanFinished { .. } => {
                    self.after_scan();
                }
                Event::Saved { gen, path } => {
                    if gen != self.gen {
                        continue;
                    }
                    self.saving = false;
                    self.saving_target = None;
                    self.snapshot = self.history.clone();
                    self.saved_path = Some(path.clone());
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.set_status(strings::saved_message(&name), false, now);
                    if let Some(dir) = &self.dir {
                        if path.parent() == Some(dir.as_path()) {
                            self.engine.open_dir(dir.clone());
                        }
                    }
                    if self.pending_close {
                        self.finish_close(ctx);
                    } else if let Some(action) = self.pending_action.take() {
                        self.execute_action(ctx, action);
                    }
                }
                Event::Failed { error, .. } => {
                    self.handle_failure(ctx, error, now);
                }
                Event::Warning { code, .. } => {
                    if code == "thumb_cache_write" && !self.thumb_cache_warned {
                        self.thumb_cache_warned = true;
                        self.set_status(strings::CACHE_UNWRITABLE.to_owned(), true, now);
                    } else if code == "jxl_animation_first_frame" {
                        self.set_status(strings::JXL_ANIMATION_FIRST_FRAME.to_owned(), false, now);
                    }
                }
            }
        }
    }

    fn apply_opened(
        &mut self,
        ctx: &egui::Context,
        path: Option<PathBuf>,
        meta: SourceMeta,
        now: Instant,
    ) {
        let preview = path
            .as_ref()
            .and_then(|path| self.preview_for(path, &meta, ctx));
        if preview.is_some() {
            if let Some(path) = &path {
                self.previews.remove(path);
            }
        }
        self.meta = Some(meta.clone());
        self.source = path.clone();
        self.tiles.clear();
        self.tile_bytes = 0;
        self.tile_order.clear();
        self.tiling = false;
        self.scalable_tiles = None;
        self.history.clear();
        self.snapshot.clear();
        self.pan = Vec2::ZERO;
        self.banner = None;
        self.failed_entries
            .remove(&path.clone().unwrap_or_default());
        self.last_sig = None;
        self.render_due = None;
        self.saved_path = None;
        self.saving_target = None;
        self.prefetch_requested.clear();
        if let Some((tex, size, sig)) = preview {
            self.display_tex = Some(tex);
            self.display_tex_size = size;
            self.display_tex_sig = Some(sig.clone());
            self.last_sig = Some(sig);
            self.pending_fit = None;
            self.loading_since = None;
        } else {
            self.loading_since = Some(now);
            self.display_tex = None;
            self.display_tex_size = Size::default();
            self.display_tex_sig = None;
            self.pending_fit = None;
        }
        self.playing = meta.capabilities.animation && meta.frame_count > 1;
        self.anim_index = 0;
        self.anim_requested = false;
        self.anim_next = self.playing.then(|| now + self.frame_delay(0));
        if let Some(path) = &path {
            if path.is_file() {
                self.state.remember(path);
            }
            if let Some(parent) = path.parent() {
                self.state.last_dir = Some(parent.to_path_buf());
            }
            self.dir = path.parent().map(|p| p.to_path_buf());
            self.selected = Some(path.clone());
            self.mark_state_dirty();
        }
        if let Some(meta) = &self.meta {
            tracing::debug!("opened {:#?} {}x{}", meta.format, meta.size.w, meta.size.h);
        }
    }

    fn handle_failure(&mut self, _ctx: &egui::Context, error: ViewerError, now: Instant) {
        tracing::warn!("failure: {}", error.log_line());
        if self.saving {
            self.saving = false;
            let name = self
                .saving_target
                .take()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| strings::FILE_FALLBACK.to_owned());
            let (first, second) = strings::save_banner(&name, &error);
            self.banner = Some(Banner { first, second });
            self.set_status(strings::SAVE_FAILED.to_owned(), true, now);
            if self.pending_close {
                self.modal = Some(Modal::ConfirmUnsaved(PendingAction::Close));
            } else if let Some(action) = self.pending_action.take() {
                self.modal = Some(Modal::ConfirmUnsaved(action));
            }
            return;
        }
        // A failed render must stop the progress indicator; a later view change
        // retries through the normal debounce (spec §3.4 / v1 §5.7).
        self.loading_since = None;
        self.pending_fit = None;
        self.render_due = None;
        // Directory scan failure keeps the old list (F14).
        if let ViewerError::Io { path, .. } = &error {
            let current_dir_failed = self.dir.as_ref() == Some(path);
            if path.is_dir() || current_dir_failed {
                self.banner = Some(Banner {
                    first: strings::dir_unreadable(path),
                    second: Some(strings::dir_permission_hint()),
                });
                self.set_status(strings::DIR_UNREADABLE.to_owned(), true, now);
                return;
            }
            if self.meta.is_none() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.open_failed(&name, &error, now);
                return;
            }
        }
        let opening = self.pending_source.is_some();
        let name = self
            .pending_source
            .as_ref()
            .or(self.selected.as_ref())
            .or(self.source.as_ref())
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| strings::FILE_FALLBACK.to_owned());
        if opening || self.meta.is_none() {
            self.open_failed(&name, &error, now);
        } else {
            // A render / animation-frame failure keeps the current image and
            // only raises the banner (spec §5.8).
            let (first, second) = strings::open_banner_first(&name, &error);
            self.banner = Some(Banner { first, second });
            self.set_status(strings::cannot_open(&name), true, now);
        }
    }

    fn open_failed(&mut self, name: &str, error: &ViewerError, now: Instant) {
        self.pending_source = None;
        self.meta = None;
        self.display_tex = None;
        self.display_tex_sig = None;
        self.tiles.clear();
        self.tile_bytes = 0;
        self.tile_order.clear();
        self.scalable_tiles = None;
        self.loading_since = None;
        self.render_due = None;
        self.playing = false;
        self.anim_next = None;
        let (first, second) = strings::open_banner_first(name, error);
        self.banner = Some(Banner { first, second });
        self.set_status(strings::cannot_open(name), true, now);
        if let Some(path) = self.selected.clone() {
            self.failed_entries.insert(path);
        }
    }

    fn set_status(&mut self, text: String, accent: bool, now: Instant) {
        self.status = Some(StatusMsg {
            text,
            until: now + STATUS_TTL,
            accent,
        });
    }

    // -------------------------------------------------------------- animation

    fn frame_delay(&self, index: u32) -> Duration {
        self.meta
            .as_ref()
            .and_then(|m| m.delays.get(index as usize).copied())
            .unwrap_or(Duration::from_millis(100))
    }

    fn pending_fit_target(&self) -> Option<Size> {
        match self.pending_fit {
            Some(ViewSig::Decode { target }) => Some(target),
            _ => self.display_tex_sig.as_ref().and_then(|sig| match sig {
                ViewSig::Decode { target } => Some(*target),
                _ => None,
            }),
        }
    }

    fn schedule_next_frame(&mut self, now: Instant) {
        if !self.playing {
            self.anim_next = None;
            return;
        }
        self.anim_next = Some(now + self.frame_delay(self.anim_index));
    }

    fn sync_animation(&mut self, now: Instant) {
        let Some(meta) = &self.meta else {
            return;
        };
        if !self.playing || meta.frame_count <= 1 {
            return;
        }
        let Some(due) = self.anim_next else {
            return;
        };
        if self.anim_requested {
            // The bounded job channel may have been full; retry shortly.
            if now.duration_since(self.anim_request_at) < Duration::from_millis(250) {
                return;
            }
            self.anim_requested = false;
        }
        if now < due {
            return;
        }
        let next = (self.anim_index + 1) % meta.frame_count.max(1);
        if self.engine.try_request_frame(self.gen, next) {
            self.anim_requested = true;
            self.anim_request_at = now;
            self.anim_next = Some(now + Duration::from_millis(16));
        } else {
            self.anim_next = Some(now + Duration::from_millis(16));
        }
    }

    // -------------------------------------------------------------- files

    fn begin_open(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if path.is_dir() {
            self.begin_dir(path);
            return;
        }
        self.pending_source = Some(path.clone());
        self.selected = Some(path.clone());
        self.scroll_to_selection = true;
        let dir = path.parent().map(|p| p.to_path_buf());
        self.gen = self.engine.open(path.clone());
        self.loading_since = Some(Instant::now());
        self.failed_entries.remove(&path);
        self.prefetch_requested.clear();
        if let Some(dir) = dir {
            // A rescan per navigation reads the whole directory (and every
            // file's header) on each keypress (spec v1.2 §5.3).
            let changed = self.dir.as_deref() != Some(dir.as_path());
            self.dir = Some(dir.clone());
            if changed {
                self.engine.open_dir(dir.clone());
            }
            self.state.last_dir = Some(dir);
        }
    }

    fn begin_dir(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        self.dir = Some(path.clone());
        self.state.last_dir = Some(path.clone());
        self.selected = None;
        self.open_first_after_scan = true;
        self.entries.clear();
        self.scan_seen.clear();
        self.scan_started = false;
        self.previews.clear();
        self.prefetch_requested.clear();
        self.engine.open_dir(path);
        self.mark_state_dirty();
    }

    fn rescan(&mut self) {
        if let Some(dir) = self.dir.clone() {
            self.last_scan = Some(Instant::now());
            self.engine.open_dir(dir);
        }
    }

    fn extend_entries(&mut self, incoming: Vec<crate::core::DirEntry>) {
        let mut existing: HashMap<PathBuf, EntryUi> = self
            .entries
            .drain(..)
            .map(|entry| (entry.path.clone(), entry))
            .collect();
        for item in incoming {
            if let Some(mut entry) = existing.remove(&item.path) {
                entry.format = item.format;
                entry.name = item.name;
                self.entries.push(entry);
            } else {
                self.entries
                    .push(EntryUi::new(item.path, item.name, item.format));
            }
        }
        // Restore entries that the incremental scan has not reached yet.
        for (_, entry) in existing {
            self.entries.push(entry);
        }
        self.entries
            .sort_by(|a, b| crate::core::natural_cmp(&a.path, &b.path));
    }

    fn after_scan(&mut self) {
        if self.scan_started {
            self.scan_started = false;
            let seen = std::mem::take(&mut self.scan_seen);
            self.entries.retain(|entry| seen.contains(&entry.path));
        }
        if self.open_first_after_scan {
            self.open_first_after_scan = false;
            if self.meta.is_none() {
                if let Some(entry) = self.entries.iter().find(|e| e.format.is_some()) {
                    self.load_selected(entry.path.clone());
                    return;
                }
                if self.entries.is_empty() {
                    self.meta = None;
                    self.source = None;
                    self.selected = None;
                    self.display_tex = None;
                    self.tiles.clear();
                }
            }
        }
        if let Some(selected) = &self.selected {
            if !self.entries.iter().any(|e| &e.path == selected) {
                // Keep the display, but the index becomes “–”.
            }
        }
    }

    fn load_selected(&mut self, path: PathBuf) {
        if self.dirty() {
            self.modal = Some(Modal::ConfirmUnsaved(PendingAction::Navigate(path)));
        } else {
            self.begin_open(path);
        }
    }

    fn navigate(&mut self, delta: isize) {
        let Some(index) = self.list_index() else {
            return;
        };
        let next = index as isize + delta;
        if next < 0 || next as usize >= self.entries.len() {
            return;
        }
        let path = self.entries[next as usize].path.clone();
        self.load_selected(path);
        self.scroll_to_selection = true;
    }

    fn execute_action(&mut self, ctx: &egui::Context, action: PendingAction) {
        match action {
            PendingAction::Navigate(path) => self.begin_open(path),
            PendingAction::Close => self.finish_close(ctx),
        }
    }

    fn finish_close(&mut self, ctx: &egui::Context) {
        self.pending_close = false;
        self.engine.shutdown();
        if self.config_dirty_at.take().is_some() {
            if let Err(error) = settings::save_config(&self.paths.config_path(), &self.config) {
                tracing::warn!("config save failed: {error}");
            }
        }
        self.save_window_state(ctx);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn save_window_state(&mut self, ctx: &egui::Context) {
        if let Some(rect) = ctx.input(|i| i.viewport().inner_rect) {
            self.state.window.width = rect.width().round().max(1.0) as u32;
            self.state.window.height = rect.height().round().max(1.0) as u32;
        }
        self.state.window.maximized = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
        self.state = self.state.clone().pruned();
        self.save_state();
    }

    fn save_state(&mut self) {
        crate::app::perf::note_write();
        if let Err(error) = settings::save_state(&self.paths.state_path(), &self.state) {
            tracing::warn!("state save failed: {error}");
        }
    }

    fn mark_state_dirty(&mut self) {
        self.state_dirty_at = Some(Instant::now());
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        match &self.modal {
            Some(Modal::Settings) | Some(Modal::Help) => {
                self.modal = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            Some(Modal::ConfirmUnsaved(_)) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            Some(Modal::ConfirmOverwrite { .. }) => {
                self.pending_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            None => {
                if self.busy() {
                    self.pending_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                } else if self.dirty() {
                    self.modal = Some(Modal::ConfirmUnsaved(PendingAction::Close));
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                } else {
                    self.engine.shutdown();
                    self.save_window_state(ctx);
                }
            }
        }
    }

    // -------------------------------------------------------------- view requests

    fn zoom_value_now(&self) -> f32 {
        match self.zoom {
            Zoom::Custom(z) => z,
            Zoom::Fit => 1.0,
        }
    }

    fn fit_zoom(display: Size, rect: ERect, ppp: f32) -> f32 {
        if display.is_empty() || rect.width() <= 1.0 || rect.height() <= 1.0 {
            return 1.0;
        }
        if display.w == 1 && display.h == 1 {
            return 1.0;
        }
        let vw = rect.width() * ppp;
        let vh = rect.height() * ppp;
        (vw / display.w as f32)
            .min(vh / display.h as f32)
            .clamp(MIN_ZOOM, MAX_ZOOM)
    }

    fn current_zoom(&mut self, display: Size, rect: ERect, ppp: f32) -> f32 {
        match self.zoom {
            Zoom::Fit => {
                let z = Self::fit_zoom(display, rect, ppp);
                self.zoom = Zoom::Fit;
                z
            }
            Zoom::Custom(z) => z.clamp(MIN_ZOOM, MAX_ZOOM),
        }
    }

    fn image_screen_rect(display: Size, zoom: f32, rect: ERect, ppp: f32, pan: Vec2) -> ERect {
        let size = Vec2::new(display.w as f32 * zoom / ppp, display.h as f32 * zoom / ppp);
        ERect::from_center_size(rect.center() + pan, size)
    }

    fn clamp_pan(&mut self, display: Size, rect: ERect, ppp: f32, zoom: f32) {
        let size = Vec2::new(display.w as f32 * zoom / ppp, display.h as f32 * zoom / ppp);
        if size.x <= rect.width() {
            self.pan.x = 0.0;
        } else {
            let m = (size.x + rect.width()) * 0.5 - rect.width() * 0.2;
            self.pan.x = self.pan.x.clamp(-m, m);
        }
        if size.y <= rect.height() {
            self.pan.y = 0.0;
        } else {
            let m = (size.y + rect.height()) * 0.5 - rect.height() * 0.2;
            self.pan.y = self.pan.y.clamp(-m, m);
        }
    }

    fn sync_view(&mut self, ctx: &egui::Context, rect: ERect, now: Instant) {
        // Consume the resize debounce even for empty or scalable views, so
        // `request_repaint` stops re-arming it (spec v1.2 §3.8).
        if let Some(at) = self.resize_at {
            if now.duration_since(at) < RESIZE_DEBOUNCE {
                return;
            }
            self.resize_at = None;
        }
        let Some(display) = self.display_size() else {
            return;
        };
        if display.is_empty() || self.gen == 0 {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let zoom = self.current_zoom(display, rect, ppp);
        self.clamp_pan(display, rect, ppp, zoom);
        if self
            .meta
            .as_ref()
            .is_some_and(|meta| meta.capabilities.scalable_render)
        {
            self.sync_scalable_view(now, display, zoom);
            return;
        }
        let target = Size::new(
            ((display.w as f32 * zoom).round() as u32).max(1),
            ((display.h as f32 * zoom).round() as u32).max(1),
        );
        let fits_texture = target.w as usize <= self.max_texture
            && target.h as usize <= self.max_texture
            && target.area() as usize * 4 <= render::UPLOAD_BUDGET;
        if fits_texture {
            self.tiling = false;
            let sig = ViewSig::Decode { target };
            let want = self.display_tex_sig.as_ref() != Some(&sig);
            let retry = self
                .last_request_at
                .map(|at| now.duration_since(at) > VIEW_RETRY)
                .unwrap_or(true);
            if want && (self.last_sig.as_ref() != Some(&sig) || retry) {
                // Zoom and resize churn: keep only the last target (spec v1.2
                // §3.4 step 7). The first paint for an image is not delayed.
                if self.display_tex_sig.is_some() {
                    match &self.render_due {
                        Some((due, at)) if due == &sig => {
                            if now.duration_since(*at) < RENDER_DEBOUNCE {
                                return;
                            }
                        }
                        _ => {
                            self.render_due = Some((sig, now));
                            return;
                        }
                    }
                }
                self.render_due = None;
                self.engine.request_view(
                    self.gen,
                    ViewRequest::Decode {
                        target,
                        quality: crate::core::DecodeQuality::Full,
                    },
                );
                self.last_sig = Some(sig);
                self.pending_fit = Some(ViewSig::Decode { target });
                self.last_request_at = Some(now);
                self.loading_since.get_or_insert(now);
            }
            return;
        }
        // Tile path.
        let image_rect = Self::image_screen_rect(display, zoom, rect, ppp, self.pan);
        let visible = self.visible_display_rect(display, image_rect, rect);
        // Tiles are cut from the full-resolution canvas at display scale
        // (spec v1.2 §3.4).
        let sig = ViewSig::Tiles {
            rect: visible,
            scale: zoom.to_bits(),
            frame: self.anim_index,
        };
        let keys = render::visible_tile_keys(display, visible);
        let missing = keys.iter().any(|key| !self.tiles.contains_key(key));
        let retry = self
            .last_request_at
            .map(|at| now.duration_since(at) > VIEW_RETRY)
            .unwrap_or(true);
        if self.last_sig.as_ref() != Some(&sig) || (missing && retry) {
            // Zoom/pan churn: render the visible tiles once the view settles
            // (spec v1.2 §3.4 step 7). The first tile set is not delayed.
            if !self.tiles.is_empty() {
                match &self.render_due {
                    Some((due, at)) if due == &sig => {
                        if now.duration_since(*at) < RENDER_DEBOUNCE {
                            return;
                        }
                    }
                    _ => {
                        self.render_due = Some((sig, now));
                        return;
                    }
                }
            }
            self.render_due = None;
            self.engine.request_view(
                self.gen,
                ViewRequest::Tiles {
                    rect: visible,
                    scale: zoom,
                },
            );
            self.last_sig = Some(sig);
            self.last_request_at = Some(now);
            self.loading_since.get_or_insert(now);
            self.tiling = true;
        }
    }

    /// 100 ms debounced `ViewRequest::Render` for SVG / PDF (spec §3.4).
    fn sync_scalable_view(&mut self, now: Instant, display: Size, zoom: f32) {
        let Some(meta) = self.meta.as_ref() else {
            return;
        };
        let format = meta.format;
        let target = render::scalable_target(format, display, zoom);
        let sig = ViewSig::Render { target };
        if self.display_tex_sig.as_ref() == Some(&sig) {
            self.loading_since = None;
            return;
        }
        if self.pending_fit.as_ref() == Some(&sig) {
            let retry = self
                .last_request_at
                .is_some_and(|at| now.duration_since(at) > Duration::from_secs(2));
            if !retry {
                return;
            }
        }
        if self.last_sig.as_ref() == Some(&sig)
            && self
                .last_request_at
                .is_some_and(|at| now.duration_since(at) < Duration::from_secs(2))
        {
            return;
        }
        match &self.render_due {
            Some((due, at)) if due == &sig => {
                if now.duration_since(*at) < RENDER_DEBOUNCE {
                    return;
                }
            }
            _ => {
                self.render_due = Some((sig, now));
                return;
            }
        }
        self.engine
            .request_view(self.gen, ViewRequest::Render { target });
        let tiled = target.w as usize > self.max_texture || target.h as usize > self.max_texture;
        // A new render replaces the previous tile set wholesale; the old fit
        // texture stays visible until the first new tile arrives.
        self.tiles.clear();
        self.tile_bytes = 0;
        self.tile_order.clear();
        self.scalable_tiles = tiled.then_some(target);
        self.pending_fit = Some(sig);
        self.last_sig = Some(ViewSig::Render { target });
        self.last_request_at = Some(now);
        self.render_due = None;
        self.loading_since.get_or_insert(now);
    }

    fn visible_display_rect(&self, display: Size, image_rect: ERect, canvas: ERect) -> Rect {
        if image_rect.width() <= 0.0 || image_rect.height() <= 0.0 {
            return Rect::full(display);
        }
        let sx = display.w as f32 / image_rect.width();
        let sy = display.h as f32 / image_rect.height();
        let x0 = ((canvas.min.x - image_rect.min.x) * sx)
            .floor()
            .clamp(0.0, display.w as f32);
        let y0 = ((canvas.min.y - image_rect.min.y) * sy)
            .floor()
            .clamp(0.0, display.h as f32);
        let x1 = ((canvas.max.x - image_rect.min.x) * sx)
            .ceil()
            .clamp(0.0, display.w as f32);
        let y1 = ((canvas.max.y - image_rect.min.y) * sy)
            .ceil()
            .clamp(0.0, display.h as f32);
        let w = (x1 - x0).max(1.0) as u32;
        let h = (y1 - y0).max(1.0) as u32;
        Rect::new(x0 as u32, y0 as u32, w, h).clamped_to(display)
    }

    // -------------------------------------------------------------- input

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if escape {
            self.handle_escape(ctx);
            return;
        }
        if self.crop.is_some() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                self.apply_crop();
            }
            return;
        }
        if self.modal.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }
        if let Some(cmd) = self.shortcut_command(ctx) {
            self.execute_command(cmd, ctx);
        }
    }

    fn shortcut_command(&self, ctx: &egui::Context) -> Option<Command> {
        let ctxb = self.command_ctx();
        let mut cmd = None;
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::CTRL, egui::Key::O) {
                cmd = Some(Command::Open);
            } else if i.consume_key(egui::Modifiers::CTRL, egui::Key::Z) {
                cmd = Some(Command::Undo);
            } else if i.consume_key(egui::Modifiers::CTRL, egui::Key::S) {
                cmd = Some(Command::SaveAs);
            } else if i.consume_key(egui::Modifiers::CTRL, egui::Key::B) {
                cmd = Some(Command::ToggleList);
            } else if i.consume_key(egui::Modifiers::CTRL, egui::Key::Comma) {
                cmd = Some(Command::Settings);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                cmd = Some(Command::Prev);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                cmd = Some(Command::Next);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp) {
                cmd = Some(Command::PagePrev);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown) {
                cmd = Some(Command::PageNext);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Plus)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Equals)
            {
                // `+` accepts `=` and the numeric keypad (spec §5.6).
                cmd = Some(Command::ZoomIn);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Minus) {
                cmd = Some(Command::ZoomOut);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::F) {
                cmd = Some(Command::Fit);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Num1) {
                cmd = Some(Command::Actual);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::R) {
                cmd = Some(Command::RotateCw);
            } else if i.consume_key(egui::Modifiers::SHIFT, egui::Key::R) {
                cmd = Some(Command::RotateCcw);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::C) {
                cmd = Some(Command::Crop);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::F11) {
                cmd = Some(Command::Fullscreen);
            } else if i.consume_key(egui::Modifiers::SHIFT, egui::Key::Questionmark)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Questionmark)
            {
                cmd = Some(Command::Help);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Space) {
                cmd = Some(Command::PlayPause);
            }
        });
        // '1' is Actual Size; '+'/keypad '+' is ZoomIn. Key::Num1 is kept for
        // Actual, so the Plus/Equals branch above must not consume it.
        if let Some(command) = cmd {
            if command.enabled(ctxb) {
                return Some(command);
            }
        }
        None
    }

    fn handle_escape(&mut self, ctx: &egui::Context) {
        // Esc does nothing while Saving, and the native dialog owns its own Esc.
        if self.saving || self.dialog.is_some() {
            return;
        }
        let modal_kind = match &self.modal {
            Some(Modal::ConfirmUnsaved(_)) => 1,
            Some(Modal::ConfirmOverwrite { .. }) => 2,
            Some(Modal::Settings) | Some(Modal::Help) => 3,
            None => 0,
        };
        match modal_kind {
            1 => {
                self.modal = None;
                self.pending_action = None;
            }
            2 => {
                if let Some(Modal::ConfirmOverwrite { target, .. }) = self.modal.take() {
                    self.reopening_save = Some(target.clone());
                    self.spawn_save_dialog(target);
                }
            }
            3 => {
                self.modal = None;
            }
            _ => {
                if self.crop.is_some() {
                    self.cancel_crop();
                } else if self.config.ui.list == ListPosition::Drawer && self.config.ui.show_list {
                    self.config.ui.show_list = false;
                    self.mark_config_dirty(ctx);
                } else if self.fullscreen {
                    self.set_fullscreen(ctx, false);
                }
            }
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    fn handle_drop(&mut self, ctx: &egui::Context) {
        if self.modal.is_some() || self.crop.is_some() {
            return;
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        if self.wayland {
            self.set_status(strings::WAYLAND_WARNING.to_owned(), true, Instant::now());
            return;
        }
        let paths: Vec<PathBuf> = dropped
            .into_iter()
            .map(|f| f.path().to_path_buf())
            .collect();
        if paths.len() > 1 {
            self.set_status(strings::ONE_FILE.to_owned(), true, Instant::now());
        }
        if let Some(first) = paths.into_iter().find(|p| !p.is_dir()) {
            self.load_selected(first);
        }
    }

    // -------------------------------------------------------------- commands

    fn execute_command(&mut self, command: Command, ctx: &egui::Context) {
        if !command.enabled(self.command_ctx()) {
            return;
        }
        match command {
            Command::Open => self.open_file_dialog(),
            Command::Prev => self.navigate(-1),
            Command::Next => self.navigate(1),
            Command::PagePrev | Command::PageNext => {
                let Some(meta) = self.meta.as_ref() else {
                    return;
                };
                let page = if command == Command::PagePrev {
                    meta.page.saturating_sub(1)
                } else {
                    meta.page.saturating_add(1)
                };
                let gen = self.engine.request_page(self.gen, page);
                if gen != self.gen {
                    self.gen = gen;
                    self.loading_since.get_or_insert_with(Instant::now);
                }
            }
            Command::ZoomIn => self.zoom_by(1.1, ctx),
            Command::ZoomOut => self.zoom_by(1.0 / 1.1, ctx),
            Command::Fit => {
                self.zoom = Zoom::Fit;
                self.last_sig = None;
            }
            Command::Actual => {
                self.zoom = Zoom::Custom(1.0);
                self.last_sig = None;
            }
            Command::RotateCw => self.rotate(1),
            Command::RotateCcw => self.rotate(-1),
            Command::Crop => self.enter_crop(),
            Command::Undo => self.undo(),
            Command::SaveAs => self.open_save_dialog(ctx),
            Command::Fullscreen => {
                let on = !self.fullscreen;
                self.set_fullscreen(ctx, on);
            }
            Command::ToggleList => {
                self.config.ui.show_list = !self.config.ui.show_list;
                self.mark_config_dirty(ctx);
            }
            Command::Help => self.modal = Some(Modal::Help),
            Command::Settings => self.modal = Some(Modal::Settings),
            Command::PlayPause => {
                self.playing = !self.playing;
                if self.playing {
                    self.anim_next = Some(Instant::now() + self.frame_delay(self.anim_index));
                } else {
                    self.anim_next = None;
                }
            }
        }
    }

    fn zoom_by(&mut self, factor: f32, ctx: &egui::Context) {
        let Some(display) = self.display_size() else {
            return;
        };
        let ppp = ctx.pixels_per_point();
        let rect = self.canvas_rect;
        let old = self.current_zoom(display, rect, ppp);
        let new = (old * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom_at_anchor(display, rect, ppp, old, new, rect.center());
        self.last_sig = None;
    }

    fn zoom_at_anchor(
        &mut self,
        display: Size,
        rect: ERect,
        ppp: f32,
        old_zoom: f32,
        new_zoom: f32,
        anchor: egui::Pos2,
    ) {
        let old_rect = Self::image_screen_rect(display, old_zoom, rect, ppp, self.pan);
        let rel = if old_rect.width() > 0.0 && old_rect.height() > 0.0 {
            Vec2::new(
                ((anchor.x - old_rect.min.x) / old_rect.width()).clamp(0.0, 1.0),
                ((anchor.y - old_rect.min.y) / old_rect.height()).clamp(0.0, 1.0),
            )
        } else {
            Vec2::splat(0.5)
        };
        self.zoom = Zoom::Custom(new_zoom);
        let new_size = Vec2::new(
            display.w as f32 * new_zoom / ppp,
            display.h as f32 * new_zoom / ppp,
        );
        let new_min = anchor - Vec2::new(rel.x * new_size.x, rel.y * new_size.y);
        self.pan = (new_min + new_size * 0.5) - rect.center();
        self.clamp_pan(display, rect, ppp, new_zoom);
    }

    fn rotate(&mut self, turns: i8) {
        if !self.meta.as_ref().is_some_and(|m| m.capabilities.editable) {
            return;
        }
        self.history.push(Edit::Rotate(turns));
        self.sync_edits();
        self.pan = Vec2::ZERO;
    }

    fn undo(&mut self) {
        if self.history.undo() {
            self.sync_edits();
            self.pan = Vec2::ZERO;
        }
    }

    fn sync_edits(&mut self) {
        self.engine
            .set_edits(self.gen, self.history.applied().to_vec());
        self.last_sig = None;
        self.pending_fit = None;
        if self.meta.is_some() {
            self.loading_since = Some(Instant::now());
        }
    }

    fn enter_crop(&mut self) {
        let Some(display) = self.display_size() else {
            return;
        };
        self.crop = Some(CropState::new(display));
        self.zoom = Zoom::Fit;
        self.pan = Vec2::ZERO;
        self.last_sig = None;
    }

    fn cancel_crop(&mut self) {
        self.crop = None;
        self.last_sig = None;
    }

    fn apply_crop(&mut self) {
        let Some(crop) = self.crop.take() else {
            return;
        };
        let Some(display) = self.display_size() else {
            return;
        };
        let Some(rect) = crop.rect else {
            // Crop(Empty) + Enter is a no-op and stays in crop mode.
            self.crop = Some(crop);
            return;
        };
        let rect = rect.clamped_to(display);
        if !rect.is_full(display) {
            self.history.push(Edit::Crop(rect));
            self.sync_edits();
            self.pan = Vec2::ZERO;
        }
        self.last_sig = None;
    }

    // -------------------------------------------------------------- dialogs

    fn open_dialog_dir(&self) -> PathBuf {
        let candidate = self
            .state
            .last_dir
            .clone()
            .or_else(|| self.dir.clone())
            .or_else(|| {
                self.source
                    .as_ref()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            });
        match candidate {
            Some(dir) if dir.is_dir() => dir,
            _ => self.paths.home.clone(),
        }
    }

    fn open_file_dialog(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let dir = self.open_dialog_dir();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = rfd::FileDialog::new()
                .set_directory(dir)
                .add_filter(
                    strings::IMAGE_FILTER,
                    &[
                        "jpg", "jpeg", "png", "apng", "webp", "gif", "bmp", "tif", "tiff", "ico",
                        "qoi", "jxl", "avif", "heic", "pdf", "psd", "svg", "mp4",
                    ],
                )
                .pick_file();
            let _ = tx.send(result);
        });
        self.dialog = Some(Dialog::Open(rx));
    }

    fn open_folder_dialog(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let dir = self.open_dialog_dir();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = rfd::FileDialog::new().set_directory(dir).pick_folder();
            let _ = tx.send(result);
        });
        self.dialog = Some(Dialog::Folder(rx));
    }

    fn poll_dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let (rx, kind) = match &dialog {
            Dialog::Open(rx) => (rx, DialogKind::Open),
            Dialog::Folder(rx) => (rx, DialogKind::Folder),
            Dialog::Save(rx) => (rx, DialogKind::Save),
        };
        match rx.try_recv() {
            Ok(Some(path)) => match kind {
                DialogKind::Open => self.load_selected(path),
                DialogKind::Folder => self.begin_dir(path),
                DialogKind::Save => self.handle_save_choice(ctx, path),
            },
            Ok(None) => self.cancelled_dialog(kind),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.dialog = Some(dialog);
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.cancelled_dialog(kind);
            }
        }
    }

    fn cancelled_dialog(&mut self, kind: DialogKind) {
        if kind == DialogKind::Save && self.pending_action.is_some() {
            let action = self.pending_action.take().unwrap_or(PendingAction::Close);
            self.modal = Some(Modal::ConfirmUnsaved(action));
        }
        self.reopening_save = None;
    }

    fn open_save_dialog(&mut self, _ctx: &egui::Context) {
        if self.dialog.is_some() || !self.command_ctx().has_history {
            return;
        }
        self.reopening_save = None;
        self.spawn_save_dialog(self.default_save_path());
    }

    fn spawn_save_dialog(&mut self, default: PathBuf) {
        let dir = default.parent().map(|p| p.to_path_buf());
        let name = default
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new()
                .set_file_name(name)
                .add_filter("JPEG", &["jpg", "jpeg"])
                .add_filter("PNG", &["png"]);
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            let _ = tx.send(dialog.save_file());
        });
        self.dialog = Some(Dialog::Save(rx));
    }

    fn default_save_path(&self) -> PathBuf {
        let Some(source) = &self.source else {
            return self.paths.home.join("image_edited.png");
        };
        if let Some(saved) = &self.saved_path {
            return saved.clone();
        }
        let ext = self
            .meta
            .as_ref()
            .map(|m| m.format.default_save_extension())
            .unwrap_or("png");
        let dir = source.parent().unwrap_or_else(|| Path::new("."));
        let stem = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "image".to_owned());
        let base = format!("{stem}_edited");
        let mut candidate = dir.join(format!("{base}.{ext}"));
        let mut n = 2;
        while candidate.exists() {
            candidate = dir.join(format!("{base}-{n}.{ext}"));
            n += 1;
        }
        candidate
    }

    fn handle_save_choice(&mut self, _ctx: &egui::Context, path: PathBuf) {
        let mut path = path;
        let encode = EncodeOptions::from_path(&path).or_else(|| {
            if path.extension().is_none() {
                let ext = self
                    .meta
                    .as_ref()
                    .map(|m| m.format.default_save_extension())
                    .unwrap_or("png");
                path.set_extension(ext);
                EncodeOptions::from_path(&path)
            } else {
                None
            }
        });
        let Some(encode) = encode else {
            self.set_status(
                strings::SAVE_EXTENSION_ERROR.to_owned(),
                true,
                Instant::now(),
            );
            self.reopening_save = Some(path.clone());
            self.spawn_save_dialog(path);
            return;
        };
        if path.exists() {
            self.reopening_save = Some(path.clone());
            self.modal = Some(Modal::ConfirmOverwrite {
                target: path,
                encode,
            });
        } else {
            self.start_saving(path, encode);
        }
    }

    fn start_saving(&mut self, target: PathBuf, encode: EncodeOptions) {
        self.modal = None;
        self.reopening_save = None;
        self.saving = true;
        self.saving_target = Some(target.clone());
        self.set_status(strings::SAVING.to_owned(), false, Instant::now());
        self.engine
            .save(self.gen, crate::core::SaveRequest { target, encode });
    }

    // -------------------------------------------------------------- config

    fn mark_config_dirty(&mut self, ctx: &egui::Context) {
        self.config_dirty_at = Some(Instant::now());
        theme::apply_style(ctx, self.config.ui.font_size);
        self.applied_font = self.config.ui.font_size;
    }

    fn apply_config_changes(&mut self, ctx: &egui::Context, old: &Config) {
        if old.ui.show_hidden != self.config.ui.show_hidden {
            self.engine.set_show_hidden(self.config.ui.show_hidden);
            self.rescan();
        }
        if old.ui.font_size != self.config.ui.font_size || old.ui != self.config.ui {
            theme::apply_style(ctx, self.config.ui.font_size);
            self.applied_font = self.config.ui.font_size;
        }
        self.config_dirty_at = Some(Instant::now());
    }

    fn tick_persistence(&mut self, now: Instant) {
        if let Some(at) = self.config_dirty_at {
            if now.duration_since(at) >= CONFIG_DEBOUNCE {
                self.config_dirty_at = None;
                if let Err(error) = settings::save_config(&self.paths.config_path(), &self.config) {
                    tracing::warn!("config save failed: {error}");
                }
            }
        }
        if let Some(at) = self.state_dirty_at {
            if now.duration_since(at) >= STATE_DEBOUNCE {
                self.state_dirty_at = None;
                self.save_state();
            }
        }
        if let Some(status) = &self.status {
            if now >= status.until {
                self.status = None;
            }
        }
    }

    // -------------------------------------------------------------- layout

    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.draw_top(ui);
        self.draw_status(ui);
        self.draw_filmstrip(ui);
        self.draw_list_panel(ui);
        self.draw_canvas(ui);
        self.draw_drawer(&ctx);
        self.draw_modals(&ctx);
    }

    fn draw_top(&mut self, ui: &mut egui::Ui) {
        if self.crop.is_some() {
            let ctx = ui.ctx().clone();
            self.draw_crop_bar(ui);
            let _ = ctx;
            return;
        }
        let ctxb = self.command_ctx();
        let presentation = self.config.ui.presentation;
        let playing = self.playing;
        let compact = self.config.ui.toolbar == Toolbar::Compact;
        let mut command = None;
        let panel = egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(6, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if compact {
                        for cmd in [
                            Command::Open,
                            Command::Prev,
                            Command::Next,
                            Command::ZoomIn,
                            Command::ZoomOut,
                            Command::Fit,
                            Command::Actual,
                        ] {
                            if command_button(ui, cmd, ctxb, presentation, playing) {
                                command = Some(cmd);
                            }
                        }
                        if ctxb.is_animation
                            && command_button(ui, Command::PlayPause, ctxb, presentation, playing)
                        {
                            command = Some(Command::PlayPause);
                        }
                        ui.menu_button(strings::MORE, |ui| {
                            let mut commands = Vec::new();
                            if ctxb.multi_page {
                                commands.push(Command::PagePrev);
                                commands.push(Command::PageNext);
                            }
                            commands.extend([
                                Command::RotateCw,
                                Command::RotateCcw,
                                Command::Crop,
                                Command::Undo,
                                Command::SaveAs,
                                Command::Fullscreen,
                                Command::ToggleList,
                                Command::Help,
                                Command::Settings,
                            ]);
                            for cmd in commands {
                                let enabled = cmd.enabled(ctxb);
                                let label = format!(
                                    "{}  {}",
                                    strings::command_full(cmd),
                                    strings::command_shortcut(cmd)
                                );
                                if ui
                                    .add_enabled(enabled, egui::Button::new(label).frame(false))
                                    .on_disabled_hover_text(strings::command_tooltip(cmd))
                                    .clicked()
                                {
                                    command = Some(cmd);
                                }
                            }
                        });
                    } else {
                        for cmd in Command::ALL {
                            if cmd == Command::PlayPause && !ctxb.is_animation {
                                continue;
                            }
                            if matches!(cmd, Command::PagePrev | Command::PageNext)
                                && !ctxb.multi_page
                            {
                                continue;
                            }
                            if command_button(ui, cmd, ctxb, presentation, playing) {
                                command = Some(cmd);
                            }
                        }
                    }
                });
            });
        self.toolbar_height = panel.response.rect.height();
        if let Some(cmd) = command {
            let ctx = ui.ctx().clone();
            self.execute_command(cmd, &ctx);
        }
    }

    fn draw_crop_bar(&mut self, ui: &mut egui::Ui) {
        let display = self.display_size().unwrap_or_default();
        let mut apply = false;
        let mut cancel = false;
        let mut changed = false;
        let mut ratio_changed = false;
        let previous = self.crop.as_ref().and_then(|state| state.rect);
        let state = self.crop.as_mut();
        egui::Panel::top("crop-bar")
            .exact_size(CROP_BAR_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show(ui, |ui| {
                let Some(state) = state else {
                    return;
                };
                ui.horizontal_centered(|ui| {
                    ui.label(strings::RATIO);
                    egui::ComboBox::from_id_salt("crop-ratio")
                        .selected_text(state.ratio.label())
                        .show_ui(ui, |ui| {
                            for ratio in [
                                CropRatio::Free,
                                CropRatio::Original,
                                CropRatio::Square,
                                CropRatio::FourThree,
                                CropRatio::SixteenNine,
                            ] {
                                if ui
                                    .selectable_value(&mut state.ratio, ratio, ratio.label())
                                    .changed()
                                {
                                    ratio_changed = true;
                                }
                            }
                        });
                    let mut rect =
                        state
                            .rect
                            .unwrap_or(Rect::new(0, 0, display.w.max(1), display.h.max(1)));
                    let has_selection = state.rect.is_some();
                    ui.add_enabled_ui(has_selection, |ui| {
                        ui.label(strings::CROP_X);
                        let mut x = rect.x as i32;
                        if ui
                            .add(egui::DragValue::new(&mut x).range(0..=display.w as i32))
                            .changed()
                        {
                            rect.x = x.max(0) as u32;
                            changed = true;
                        }
                        ui.label(strings::CROP_Y);
                        let mut y = rect.y as i32;
                        if ui
                            .add(egui::DragValue::new(&mut y).range(0..=display.h as i32))
                            .changed()
                        {
                            rect.y = y.max(0) as u32;
                            changed = true;
                        }
                        ui.label(strings::CROP_W);
                        let mut w = rect.w as i32;
                        if ui
                            .add(egui::DragValue::new(&mut w).range(1..=display.w as i32))
                            .changed()
                        {
                            rect.w = w.max(1) as u32;
                            changed = true;
                        }
                        ui.label(strings::CROP_H);
                        let mut h = rect.h as i32;
                        if ui
                            .add(egui::DragValue::new(&mut h).range(1..=display.h as i32))
                            .changed()
                        {
                            rect.h = h.max(1) as u32;
                            changed = true;
                        }
                    });
                    if changed && has_selection {
                        state.rect = Some(rect.clamped_to(display));
                    }
                    ui.add_space(8.0);
                    let can_apply = state.rect.is_some();
                    if ui
                        .add_enabled(can_apply, egui::Button::new(strings::APPLY))
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button(strings::CANCEL).clicked() {
                        cancel = true;
                    }
                });
            });
        if changed {
            if let Some(state) = &mut self.crop {
                if let Some(mut rect) = state.rect {
                    if ratio_changed {
                        let value = state
                            .ratio
                            .value(state.original)
                            .unwrap_or_else(|| rect.w as f32 / rect.h.max(1) as f32);
                        rect = refit_ratio(rect, value, display, state.original);
                    } else if let Some(value) = state.ratio.value(state.original) {
                        let prev = previous.unwrap_or(rect);
                        let w_changed = rect.w != prev.w;
                        let h_changed = rect.h != prev.h;
                        if h_changed && !w_changed {
                            rect.w = ((rect.h as f32) * value).round().max(1.0) as u32;
                        } else if w_changed && !h_changed {
                            rect.h = ((rect.w as f32) / value).round().max(1.0) as u32;
                        }
                        let max_w = display.w.saturating_sub(rect.x).max(1);
                        let max_h = display.h.saturating_sub(rect.y).max(1);
                        if rect.w > max_w || rect.h > max_h {
                            let scale =
                                (max_w as f32 / rect.w as f32).min(max_h as f32 / rect.h as f32);
                            rect.w = ((rect.w as f32 * scale).round().max(1.0)) as u32;
                            rect.h = ((rect.h as f32 * scale).round().max(1.0)) as u32;
                        }
                    }
                    state.rect = Some(rect.clamped_to(display));
                }
            }
        }
        if apply {
            self.apply_crop();
        } else if cancel {
            self.cancel_crop();
        }
    }

    fn draw_status(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let format = self.meta.as_ref().map(|m| m.format);
        let page_info = self
            .meta
            .as_ref()
            .filter(|m| m.capabilities.multi_page)
            .map(|m| (m.page, m.frame_count));
        let display = self.display_size();
        let index = self.list_index();
        let total = self.entries.len();
        let name = self
            .source
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let path = self
            .source
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let zoom = match self.zoom {
            Zoom::Custom(z) => z,
            Zoom::Fit => display
                .map(|d| Self::fit_zoom(d, self.canvas_rect, ctx.pixels_per_point()))
                .unwrap_or(1.0),
        };
        let status = self.status.as_ref().map(|s| (s.text.clone(), s.accent));
        let cropped = matches!(self.history.applied().last(), Some(Edit::Crop(_)));
        egui::Panel::bottom("status")
            .exact_size(STATUS_HEIGHT)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 2)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let idx = index
                        .map(|i| format!("{}/{}", i + 1, total))
                        .unwrap_or_else(|| format!("–/{}", total));
                    let label = if name.is_empty() {
                        idx
                    } else {
                        format!("{idx}  {name}")
                    };
                    ui.label(RichText::new(label).small().color(theme::TEXT))
                        .on_hover_text(path);
                    if cropped {
                        ui.label(RichText::new(strings::CROPPED).small().color(theme::ACCENT));
                    }
                    if let Some((text, accent)) = status {
                        ui.label(RichText::new(text).small().color(if accent {
                            theme::WARN
                        } else {
                            theme::MUTED
                        }));
                    }
                    if self
                        .loading_since
                        .is_some_and(|at| at.elapsed() > Duration::from_millis(200))
                    {
                        ui.label(RichText::new(strings::DECODING).small().color(theme::MUTED));
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if let Some((page, count)) = page_info {
                            ui.label(
                                RichText::new(format!(
                                    "{} {}/{}",
                                    strings::PAGE_LABEL,
                                    page + 1,
                                    count
                                ))
                                .small()
                                .color(theme::MUTED),
                            );
                        }
                        if let Some(format) = format {
                            ui.label(
                                RichText::new(format.display_name())
                                    .small()
                                    .color(theme::MUTED),
                            );
                            let percent = zoom * 100.0;
                            ui.label(
                                RichText::new(format!("{percent:.0}%"))
                                    .small()
                                    .color(theme::MUTED),
                            );
                            if let Some(size) = display {
                                ui.label(
                                    RichText::new(strings::size_label_for(format, size.w, size.h))
                                        .small()
                                        .color(theme::MUTED),
                                );
                            }
                        }
                    });
                });
            });
    }

    fn draw_list_panel(&mut self, ui: &mut egui::Ui) {
        if self.dir.is_none()
            || !self.config.ui.show_list
            || self.config.ui.list != ListPosition::Rail
        {
            return;
        }
        let mut action = None;
        egui::Panel::left("rail")
            .exact_size(RAIL_WIDTH)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(6, 6)),
            )
            .show(ui, |ui| {
                action = self.draw_list_contents(ui, true);
            });
        if let Some(action) = action {
            let ctx = ui.ctx().clone();
            self.apply_list_action(&ctx, action);
        }
    }

    fn draw_drawer(&mut self, ctx: &egui::Context) {
        if !self.config.ui.show_list || self.config.ui.list != ListPosition::Drawer {
            return;
        }
        let mut open = true;
        let mut action = None;
        let mut close = false;
        let mut folder = false;
        let top = if self.crop.is_some() {
            CROP_BAR_HEIGHT
        } else {
            self.toolbar_height
        };
        egui::Window::new(strings::DIRECTORY_LIST)
            .id(egui::Id::unique("drawer-window"))
            .collapsible(false)
            .resizable(false)
            .fixed_pos(egui::pos2(8.0, top + 4.0))
            .fixed_size(egui::vec2(DRAWER_WIDTH, DRAWER_MAX_HEIGHT))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(strings::count_label(self.entries.len())).small());
                    if ui.small_button(strings::OPEN_FOLDER).clicked() {
                        folder = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button(strings::CLOSE).clicked() {
                            close = true;
                        }
                    });
                });
                action = self.draw_list_contents_with_header(ui, true, false);
            });
        if !open || close {
            self.config.ui.show_list = false;
            self.mark_config_dirty(ctx);
        }
        if folder {
            self.open_folder_dialog();
        }
        if let Some(action) = action {
            self.apply_list_action(ctx, action);
        }
    }

    fn draw_filmstrip(&mut self, ui: &mut egui::Ui) {
        if self.dir.is_none()
            || !self.config.ui.show_list
            || self.config.ui.list != ListPosition::Filmstrip
        {
            return;
        }
        // The panel is anchored at the window bottom while the status bar is
        // painted over it; add the status height so the strip's content stays
        // above the status line (spec §5.1: density + 40 px visible strip).
        let height = self.config.ui.density.px() + 40.0 + STATUS_HEIGHT;
        let mut action = None;
        egui::Panel::bottom("filmstrip")
            .exact_size(height)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(6, 4)),
            )
            .show(ui, |ui| {
                action = self.draw_list_contents(ui, false);
            });
        if let Some(action) = action {
            let ctx = ui.ctx().clone();
            self.apply_list_action(&ctx, action);
        }
    }

    fn draw_list_contents(&mut self, ui: &mut egui::Ui, vertical: bool) -> Option<PathBuf> {
        self.draw_list_contents_with_header(ui, vertical, true)
    }

    fn draw_list_contents_with_header(
        &mut self,
        ui: &mut egui::Ui,
        vertical: bool,
        header: bool,
    ) -> Option<PathBuf> {
        let mut open_folder = false;
        if vertical && header {
            ui.horizontal(|ui| {
                ui.label(RichText::new(strings::count_label(self.entries.len())).small());
                if ui.small_button(strings::OPEN_FOLDER).clicked() {
                    open_folder = true;
                }
            });
        }
        if self.entries.is_empty() {
            ui.label(
                RichText::new(strings::NO_RECENT)
                    .small()
                    .color(theme::MUTED),
            );
            return None;
        }
        let density = self.config.ui.density.px();
        let row_h = density + 10.0;
        let disabled = self.crop.is_some() || self.modal.is_some() || self.busy();
        let action = if vertical {
            let total = self.entries.len();
            let mut clicked = None;
            let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if self.scroll_to_selection {
                if let Some(index) = self.list_index() {
                    area = area.vertical_scroll_offset((index as f32 * row_h - 80.0).max(0.0));
                }
                self.scroll_to_selection = false;
            }
            area.show_rows(ui, row_h, total, |ui, range| {
                for index in range {
                    let resp = self.list_item(ui, index, density, disabled);
                    if resp.clicked() && !disabled {
                        clicked = Some(index);
                    }
                }
            });
            clicked.map(|i| self.entries[i].path.clone())
        } else {
            let mut clicked = None;
            egui::ScrollArea::horizontal()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for index in 0..self.entries.len() {
                            let resp = self.list_item(ui, index, density, disabled);
                            if resp.clicked() && !disabled {
                                clicked = Some(index);
                            }
                        }
                    });
                });
            clicked.map(|i| self.entries[i].path.clone())
        };
        if open_folder {
            self.open_folder_dialog();
        }
        action
    }

    fn list_item(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        density: f32,
        disabled: bool,
    ) -> egui::Response {
        self.ensure_thumbnail(index);
        let selected = self
            .selected
            .as_ref()
            .is_some_and(|p| p == &self.entries[index].path);
        let open_failed = self.failed_entries.contains(&self.entries[index].path);
        let horizontal = self.config.ui.list == ListPosition::Filmstrip;
        let width = if horizontal {
            density + 12.0
        } else if self.config.ui.list == ListPosition::Drawer {
            (DRAWER_WIDTH - 32.0).max(RAIL_WIDTH)
        } else {
            ui.available_width().min(RAIL_WIDTH - 16.0)
        };
        let height = density + 8.0;
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(width.max(density + 8.0), height),
            if disabled {
                Sense::hover()
            } else {
                Sense::click()
            },
        );
        let painter = ui.painter_at(rect);
        let bg = if selected {
            theme::ACCENT.gamma_multiply(0.28)
        } else if resp.hovered() && !disabled {
            theme::CARD_HOVER
        } else {
            theme::CARD
        };
        painter.rect_filled(rect, CornerRadius::same(4), bg);
        if selected {
            painter.rect_stroke(
                rect,
                CornerRadius::same(4),
                Stroke::new(1.0, theme::ACCENT),
                StrokeKind::Inside,
            );
        }
        let thumb_rect = ERect::from_min_size(rect.min + Vec2::new(4.0, 4.0), Vec2::splat(density));
        painter.rect_filled(thumb_rect, CornerRadius::same(2), theme::CHECK_A);
        let entry = &self.entries[index];
        let mut tex = None;
        if let Some(thumb) = &entry.thumb {
            let alpha = entry
                .fade_start
                .map(|t| (t.elapsed().as_secs_f32() / 0.15).min(1.0))
                .unwrap_or(1.0);
            let source = if entry.thumb_size.is_empty() {
                Size::new(1, 1)
            } else {
                entry.thumb_size
            };
            let scale = (density / source.w as f32).min(density / source.h as f32);
            let size = Vec2::new(source.w as f32 * scale, source.h as f32 * scale);
            let dest = ERect::from_center_size(thumb_rect.center(), size);
            painter.image(
                thumb.id(),
                dest,
                ERect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE.gamma_multiply(alpha),
            );
            tex = Some(thumb.id());
        } else {
            painter.text(
                thumb_rect.center(),
                Align2::CENTER_CENTER,
                "…",
                FontId::proportional(16.0),
                theme::MUTED,
            );
        }
        if open_failed || matches!(entry.state, ThumbState::Failed(_)) {
            painter.text(
                thumb_rect.right_top() + Vec2::new(-2.0, 2.0),
                Align2::RIGHT_TOP,
                "⚠",
                FontId::proportional(11.0),
                theme::WARN,
            );
        }
        if horizontal {
            let bar = ERect::from_min_max(
                egui::pos2(thumb_rect.left(), thumb_rect.bottom() - 18.0),
                thumb_rect.right_bottom(),
            );
            painter.rect_filled(bar, CornerRadius::same(2), Color32::from_black_alpha(170));
            let name = truncate_name(&entry.name, bar.width() - 6.0, 11.0);
            painter.text(
                egui::pos2(bar.left() + 3.0, bar.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(11.0),
                theme::TEXT,
            );
        } else {
            let text_rect = ERect::from_min_max(
                egui::pos2(thumb_rect.right() + 6.0, rect.top() + 4.0),
                egui::pos2(rect.right() - 4.0, rect.bottom() - 4.0),
            );
            let name = truncate_name(
                &entry.name,
                text_rect.width(),
                self.config.ui.font_size as f32,
            );
            painter.text(
                egui::pos2(text_rect.left(), text_rect.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(self.config.ui.font_size as f32),
                theme::TEXT,
            );
        }
        let path = entry.path.clone();
        let format = entry.format;
        let reason = if open_failed {
            Some("無法開啟".to_owned())
        } else {
            match &entry.state {
                ThumbState::Failed(reason) => Some(reason.clone()),
                _ => None,
            }
        };
        let resp = resp.on_hover_ui(|ui| {
            ui.label(path.display().to_string());
            if let Ok(meta) = std::fs::metadata(&path) {
                ui.label(format!("{} bytes", meta.len()));
            }
            if let Some(format) = format {
                ui.label(format.display_name());
            } else {
                ui.label("⚠ 格式不符");
            }
            if let Some(reason) = &reason {
                ui.label(RichText::new(reason).color(theme::WARN));
            }
        });
        let _ = tex;
        resp
    }

    fn ensure_thumbnail(&mut self, index: usize) {
        if self.crop.is_some() || self.modal.is_some() || self.busy() {
            return;
        }
        let now = Instant::now();
        match &self.entries[index].state {
            ThumbState::Idle => {}
            ThumbState::Requested(at) if now.duration_since(*at) > THUMB_RETRY => {}
            _ => return,
        }
        if self.entries[index].format.is_none() {
            self.entries[index].state = ThumbState::Failed("格式不符".to_owned());
            return;
        }
        let path = self.entries[index].path.clone();
        let Some(key) = thumb_key_for(&path) else {
            self.entries[index].state = ThumbState::Failed("無法讀取檔案資訊".to_owned());
            return;
        };
        self.entries[index].state = ThumbState::Requested(now);
        self.entries[index].key = Some(key.clone());
        let gen = self.gen;
        self.engine.request_thumbnail(gen, key);
    }

    fn apply_list_action(&mut self, _ctx: &egui::Context, path: PathBuf) {
        self.scroll_to_selection = true;
        self.load_selected(path);
    }

    // -------------------------------------------------------------- canvas

    fn draw_canvas(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ui, |ui| {
                let rect = ui.max_rect();
                self.canvas_rect = rect;
                if self.meta.is_none() {
                    self.draw_empty(ui, rect);
                    self.draw_banner_ui(ui, rect);
                    return;
                }
                let display = self.display_size().unwrap_or_default();
                let ppp = ctx.pixels_per_point();
                let zoom = self.current_zoom(display, rect, ppp);
                self.clamp_pan(display, rect, ppp, zoom);
                let image_rect = Self::image_screen_rect(display, zoom, rect, ppp, self.pan);
                let response = ui.allocate_response(rect.size(), Sense::click_and_drag());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, CornerRadius::ZERO, theme::BG);
                if !display.is_empty() {
                    // Opaque formats would hide the checkerboard, so only
                    // paint it where it can show through (spec v1.2 §3.8).
                    if self
                        .meta
                        .as_ref()
                        .is_some_and(|meta| meta.format.has_alpha())
                    {
                        paint_checker(&painter, rect, image_rect);
                    }
                    self.paint_image(&painter, image_rect, display, zoom, rect);
                }
                if self.crop.is_some() {
                    self.crop_ui(&response, &painter, rect, image_rect, display, ppp);
                } else {
                    self.pan_zoom_ui(&ctx, &response, rect, display, zoom, ppp);
                }
                self.sync_view(&ctx, rect, Instant::now());
                self.draw_progress(&painter, rect);
                self.draw_banner_ui(ui, rect);
            });
    }

    fn paint_image(
        &mut self,
        painter: &egui::Painter,
        image_rect: ERect,
        display: Size,
        _zoom: f32,
        canvas: ERect,
    ) {
        let scalable = self
            .meta
            .as_ref()
            .is_some_and(|meta| meta.capabilities.scalable_render);
        if let (true, Some(target)) = (scalable, self.scalable_tiles) {
            self.paint_scalable_tiles(painter, image_rect, display, canvas, target);
            return;
        }
        let use_tiles = !scalable
            && (image_rect.width() as usize > self.max_texture
                || image_rect.height() as usize > self.max_texture
                || self.tiling);
        if use_tiles {
            // Keep the last complete texture underneath while tiles arrive, so
            // a zoom or page change never flashes the checkerboard (§3.4).
            if let Some(tex) = &self.display_tex {
                painter.image(
                    tex.id(),
                    image_rect,
                    ERect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            let visible = self.visible_display_rect(display, image_rect, canvas);
            let keys = render::visible_tile_keys(display, visible);
            let keep: HashSet<TileKey> = keys.iter().copied().collect();
            for key in &keys {
                if let Some((tex, _)) = self.tiles.get(key) {
                    let rect = render::tile_full_rect(display, *key);
                    let (x0, y0, x1, y1) = (rect.x, rect.y, rect.right(), rect.bottom());
                    let rect = ERect::from_min_max(
                        egui::pos2(
                            image_rect.min.x + (x0 as f32 / display.w as f32) * image_rect.width(),
                            image_rect.min.y + (y0 as f32 / display.h as f32) * image_rect.height(),
                        ),
                        egui::pos2(
                            image_rect.min.x + (x1 as f32 / display.w as f32) * image_rect.width(),
                            image_rect.min.y + (y1 as f32 / display.h as f32) * image_rect.height(),
                        ),
                    );
                    painter.image(
                        tex.id(),
                        rect,
                        ERect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                    self.tile_order.push_back(*key);
                }
            }
            self.evict_tiles(&keep);
            let all = keys.iter().all(|key| self.tiles.contains_key(key));
            if all {
                self.loading_since = None;
            }
            return;
        }
        if let Some(tex) = &self.display_tex {
            painter.image(
                tex.id(),
                image_rect,
                ERect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    /// Paint the 512² slices of a scalable render (spec §3.4). The previous
    /// texture stays underneath until every visible tile has arrived.
    fn paint_scalable_tiles(
        &mut self,
        painter: &egui::Painter,
        image_rect: ERect,
        display: Size,
        canvas: ERect,
        target: Size,
    ) {
        if let Some(tex) = &self.display_tex {
            painter.image(
                tex.id(),
                image_rect,
                ERect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let visible = self.visible_display_rect(display, image_rect, canvas);
        let sx = target.w as f32 / display.w.max(1) as f32;
        let sy = target.h as f32 / display.h.max(1) as f32;
        let rect = Rect::new(
            (visible.x as f32 * sx).floor().max(0.0) as u32,
            (visible.y as f32 * sy).floor().max(0.0) as u32,
            ((visible.w as f32 * sx).ceil() as u32).max(1),
            ((visible.h as f32 * sy).ceil() as u32).max(1),
        )
        .clamped_to(target);
        let keys = render::visible_tile_keys(target, rect);
        let keep: HashSet<TileKey> = keys.iter().copied().collect();
        for key in &keys {
            if let Some((tex, _)) = self.tiles.get(key) {
                let tile = render::tile_full_rect(target, *key);
                let (x0, y0, x1, y1) = (tile.x, tile.y, tile.right(), tile.bottom());
                let rect = ERect::from_min_max(
                    egui::pos2(
                        image_rect.min.x + (x0 as f32 / target.w as f32) * image_rect.width(),
                        image_rect.min.y + (y0 as f32 / target.h as f32) * image_rect.height(),
                    ),
                    egui::pos2(
                        image_rect.min.x + (x1 as f32 / target.w as f32) * image_rect.width(),
                        image_rect.min.y + (y1 as f32 / target.h as f32) * image_rect.height(),
                    ),
                );
                painter.image(
                    tex.id(),
                    rect,
                    ERect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                self.tile_order.push_back(*key);
            }
        }
        self.evict_tiles(&keep);
        if keys.iter().all(|key| self.tiles.contains_key(key)) {
            self.loading_since = None;
            if matches!(self.pending_fit, Some(ViewSig::Render { .. })) {
                self.display_tex_sig = self.pending_fit.take();
            }
        }
    }

    fn evict_tiles(&mut self, keep: &HashSet<TileKey>) {
        let fit_bytes = self.display_tex_size.area() as usize * 4
            + self
                .previews
                .values()
                .map(|(_, size)| size.area() as usize * 4)
                .sum::<usize>();
        while self.tile_bytes + fit_bytes > MAX_TILE_BYTES {
            let Some(key) = self.tile_order.pop_front() else {
                break;
            };
            if keep.contains(&key) {
                self.tile_order.push_back(key);
                break;
            }
            if let Some((tex, bytes)) = self.tiles.remove(&key) {
                self.tile_bytes = self.tile_bytes.saturating_sub(bytes);
                drop(tex);
            }
        }
    }

    fn pan_zoom_ui(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        rect: ERect,
        display: Size,
        zoom: f32,
        ppp: f32,
    ) {
        if response.hovered() {
            let (scroll, pinch, pointer) = ctx.input(|i| {
                (
                    i.smooth_scroll_delta.y,
                    i.zoom_delta(),
                    i.pointer.hover_pos(),
                )
            });
            if scroll != 0.0 {
                let factor = 1.1f32.powf(scroll / 40.0);
                let anchor = pointer.unwrap_or(rect.center());
                let new = (zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
                self.zoom_at_anchor(display, rect, ppp, zoom, new, anchor);
                self.last_sig = None;
            }
            if (pinch - 1.0).abs() > 1e-4 {
                let anchor = pointer.unwrap_or(rect.center());
                let new = (zoom * pinch).clamp(MIN_ZOOM, MAX_ZOOM);
                self.zoom_at_anchor(display, rect, ppp, zoom, new, anchor);
                self.last_sig = None;
            }
        }
        if response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                if matches!(self.zoom, Zoom::Fit) {
                    let new = 1.0f32.clamp(MIN_ZOOM, MAX_ZOOM);
                    self.zoom_at_anchor(display, rect, ppp, zoom, new, pos);
                    self.zoom = Zoom::Custom(1.0);
                } else {
                    self.zoom = Zoom::Fit;
                }
                self.last_sig = None;
            }
        }
        if response.dragged_by(egui::PointerButton::Primary)
            || response.dragged_by(egui::PointerButton::Middle)
        {
            self.pan += response.drag_delta();
        }
        if response.hovered() {
            ctx.set_cursor_icon(if response.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
    }

    fn crop_ui(
        &mut self,
        response: &egui::Response,
        painter: &egui::Painter,
        rect: ERect,
        image_rect: ERect,
        display: Size,
        _ppp: f32,
    ) {
        let Some(state) = self.crop.as_mut() else {
            return;
        };
        let to_screen = |rect: Rect| -> ERect {
            ERect::from_min_max(
                egui::pos2(
                    image_rect.min.x + (rect.x as f32 / display.w as f32) * image_rect.width(),
                    image_rect.min.y + (rect.y as f32 / display.h as f32) * image_rect.height(),
                ),
                egui::pos2(
                    image_rect.min.x
                        + (rect.right() as f32 / display.w as f32) * image_rect.width(),
                    image_rect.min.y
                        + (rect.bottom() as f32 / display.h as f32) * image_rect.height(),
                ),
            )
        };
        let to_image = |pos: egui::Pos2| -> (f32, f32) {
            let x = ((pos.x - image_rect.min.x) / image_rect.width().max(1.0) * display.w as f32)
                .clamp(0.0, display.w as f32);
            let y = ((pos.y - image_rect.min.y) / image_rect.height().max(1.0) * display.h as f32)
                .clamp(0.0, display.h as f32);
            (x, y)
        };
        if response.drag_started() {
            if let Some(pos) = response.interact_pointer_pos() {
                let screen_rect = state.rect.map(to_screen);
                let handle = match screen_rect {
                    Some(selection) => hit_handle(selection, pos).unwrap_or_else(|| {
                        if selection.contains(pos) {
                            Handle::Move
                        } else {
                            Handle::New
                        }
                    }),
                    None => Handle::New,
                };
                let image_pos = to_image(pos);
                state.drag = Some(CropDrag {
                    handle,
                    start_rect: state.rect,
                    start: image_pos,
                    moved: false,
                });
            }
        }
        if let Some(drag) = &mut state.drag {
            if response.dragged() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let current = to_image(pos);
                    if (current.0 - drag.start.0).abs() > 1.0
                        || (current.1 - drag.start.1).abs() > 1.0
                    {
                        drag.moved = true;
                    }
                    let ratio = state.ratio.value(state.original);
                    state.rect = Some(drag_rect(drag, current, ratio, display, state.original));
                }
            }
            if response.drag_stopped() {
                let moved = drag.moved;
                let handle = drag.handle;
                state.drag = None;
                if handle == Handle::New
                    && (!moved || state.rect.is_some_and(|r| r.w < 1 || r.h < 1))
                {
                    state.rect = None;
                }
                if let Some(rect) = state.rect {
                    state.rect = Some(constrain_rect(
                        rect,
                        display,
                        state.ratio,
                        state.original,
                        None,
                    ));
                }
            }
        }
        // Dim outside the selection.
        if let Some(selection) = state.rect.map(to_screen) {
            let dim = Color32::from_black_alpha(150);
            for area in [
                ERect::from_min_max(rect.min, egui::pos2(rect.max.x, selection.min.y)),
                ERect::from_min_max(egui::pos2(rect.min.x, selection.max.y), rect.max),
                ERect::from_min_max(
                    egui::pos2(rect.min.x, selection.min.y),
                    egui::pos2(selection.min.x, selection.max.y),
                ),
                ERect::from_min_max(
                    egui::pos2(selection.max.x, selection.min.y),
                    egui::pos2(rect.max.x, selection.max.y),
                ),
            ] {
                if area.width() > 0.0 && area.height() > 0.0 {
                    painter.rect_filled(area.intersect(rect), CornerRadius::ZERO, dim);
                }
            }
            painter.rect_stroke(
                selection,
                CornerRadius::ZERO,
                Stroke::new(1.5, theme::ACCENT),
                StrokeKind::Inside,
            );
            for (_handle, point) in handle_points(selection) {
                painter.rect_filled(
                    ERect::from_center_size(point, Vec2::splat(8.0)),
                    CornerRadius::same(1),
                    theme::ACCENT,
                );
            }
        } else {
            painter.rect_stroke(
                image_rect,
                CornerRadius::ZERO,
                Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.7)),
                StrokeKind::Inside,
            );
        }
        if response.hovered() {
            let cursor = state
                .rect
                .map(to_screen)
                .and_then(|selection| response.hover_pos().and_then(|p| hit_handle(selection, p)))
                .map(handle_cursor)
                .unwrap_or(egui::CursorIcon::Crosshair);
            ctx_cursor(response, cursor);
        }
    }

    fn draw_empty(&mut self, ui: &mut egui::Ui, rect: ERect) {
        let mut open_file = false;
        let mut open_folder = false;
        let mut open_recent: Option<PathBuf> = None;
        let recent: Vec<PathBuf> = self.state.recent_for_empty().cloned().collect();
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(ERect::from_center_size(
                rect.center(),
                Vec2::new(520.0, 420.0),
            )),
            |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(20.0);
                    ui.heading(strings::APP_TITLE);
                    ui.add_space(18.0);
                    if ui
                        .add_sized(
                            [220.0, 44.0],
                            egui::Button::new(RichText::new(strings::OPEN_FILE).size(16.0)),
                        )
                        .clicked()
                    {
                        open_file = true;
                    }
                    ui.add_space(8.0);
                    let hint = if self.wayland {
                        strings::EMPTY_CLI_ONLY
                    } else {
                        strings::EMPTY_DROP
                    };
                    ui.label(RichText::new(hint).color(theme::MUTED));
                    if self.wayland {
                        ui.add_space(6.0);
                        ui.label(RichText::new(strings::WAYLAND_WARNING).color(theme::WARN));
                    }
                    ui.add_space(16.0);
                    if recent.is_empty() {
                        ui.label(RichText::new(strings::NO_RECENT).color(theme::MUTED));
                    } else {
                        ui.label(RichText::new(strings::RECENT).color(theme::MUTED));
                        for path in recent {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            if ui
                                .add(egui::Button::new(name).frame(false))
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                open_recent = Some(path.clone());
                            }
                        }
                    }
                    ui.add_space(12.0);
                    if ui
                        .add(egui::Button::new(strings::OPEN_FOLDER).frame(false))
                        .clicked()
                    {
                        open_folder = true;
                    }
                });
            },
        );
        if open_file {
            self.open_file_dialog();
        }
        if open_folder {
            self.open_folder_dialog();
        }
        if let Some(path) = open_recent {
            self.load_selected(path);
        }
    }

    fn draw_progress(&self, painter: &egui::Painter, rect: ERect) {
        let Some(since) = self.loading_since else {
            return;
        };
        if since.elapsed() < Duration::from_millis(200) {
            return;
        }
        painter.rect_filled(
            ERect::from_min_size(rect.min, Vec2::new(rect.width(), 2.0)),
            CornerRadius::ZERO,
            theme::ACCENT,
        );
    }

    fn draw_banner_ui(&mut self, ui: &mut egui::Ui, rect: ERect) {
        let Some(banner) = &self.banner else {
            return;
        };
        let height = if banner.second.is_some() { 52.0 } else { 34.0 };
        let banner_rect = ERect::from_min_size(rect.min, Vec2::new(rect.width(), height));
        let mut close = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(banner_rect), |ui| {
            egui::Frame::new()
                .fill(theme::ERROR_BG)
                .stroke(Stroke::new(1.0, theme::DANGER))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&banner.first).color(theme::TEXT));
                            if let Some(second) = &banner.second {
                                ui.label(RichText::new(second).small().color(theme::MUTED));
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
                            if ui.small_button("×").clicked() {
                                close = true;
                            }
                        });
                    });
                });
        });
        if close {
            self.banner = None;
        }
    }

    // -------------------------------------------------------------- modals

    fn draw_modals(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.modal.clone() else {
            return;
        };
        // Dim the whole window; the modal window is created after it so it is
        // painted on top.
        egui::Area::new(egui::Id::unique("modal-dim"))
            .order(egui::Order::Middle)
            .fixed_pos(ctx.content_rect().min)
            .show(ctx, |ui| {
                let rect = ctx.content_rect();
                let _response = ui.allocate_response(rect.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(170));
            });
        match modal {
            Modal::Settings => self.settings_modal(ctx),
            Modal::Help => self.help_modal(ctx),
            Modal::ConfirmUnsaved(_) => self.unsaved_modal(ctx),
            Modal::ConfirmOverwrite { .. } => self.overwrite_modal(ctx),
        }
    }

    fn settings_modal(&mut self, ctx: &egui::Context) {
        let old = self.config.clone();
        let mut changed = false;
        let mut close = false;
        let mut folder = false;
        let mut reset = false;
        egui::Window::new(strings::SETTINGS)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .min_width(560.0)
            .max_width(560.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(520.0)
                    .show(ui, |ui| {
                        ui.heading(strings::SETTINGS_UI);
                        egui::Grid::new("ui-grid").num_columns(2).show(ui, |ui| {
                            ui.label(strings::TOOLBAR_LABEL);
                            egui::ComboBox::from_id_salt("toolbar")
                                .selected_text(match self.config.ui.toolbar {
                                    Toolbar::Fixed => strings::TOOLBAR_FIXED,
                                    Toolbar::Compact => strings::TOOLBAR_COMPACT,
                                })
                                .show_ui(ui, |ui| {
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.toolbar,
                                            Toolbar::Fixed,
                                            strings::TOOLBAR_FIXED,
                                        )
                                        .changed();
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.toolbar,
                                            Toolbar::Compact,
                                            strings::TOOLBAR_COMPACT,
                                        )
                                        .changed();
                                });
                            ui.end_row();
                            ui.label(strings::LIST_LABEL);
                            egui::ComboBox::from_id_salt("list")
                                .selected_text(match self.config.ui.list {
                                    ListPosition::Rail => strings::LIST_RAIL,
                                    ListPosition::Filmstrip => strings::LIST_FILMSTRIP,
                                    ListPosition::Drawer => strings::LIST_DRAWER,
                                })
                                .show_ui(ui, |ui| {
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.list,
                                            ListPosition::Rail,
                                            strings::LIST_RAIL,
                                        )
                                        .changed();
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.list,
                                            ListPosition::Filmstrip,
                                            strings::LIST_FILMSTRIP,
                                        )
                                        .changed();
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.list,
                                            ListPosition::Drawer,
                                            strings::LIST_DRAWER,
                                        )
                                        .changed();
                                });
                            ui.end_row();
                            ui.label(strings::DENSITY_LABEL);
                            ui.horizontal(|ui| {
                                changed |= ui
                                    .selectable_value(&mut self.config.ui.density, Density::S, "S")
                                    .changed();
                                changed |= ui
                                    .selectable_value(&mut self.config.ui.density, Density::M, "M")
                                    .changed();
                                changed |= ui
                                    .selectable_value(&mut self.config.ui.density, Density::L, "L")
                                    .changed();
                            });
                            ui.end_row();
                            ui.label(strings::PRESENTATION_LABEL);
                            egui::ComboBox::from_id_salt("presentation")
                                .selected_text(match self.config.ui.presentation {
                                    Presentation::Short => strings::PRESENTATION_SHORT,
                                    Presentation::ShortFull => strings::PRESENTATION_SHORT_FULL,
                                    Presentation::Full => strings::PRESENTATION_FULL,
                                })
                                .show_ui(ui, |ui| {
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.presentation,
                                            Presentation::Short,
                                            strings::PRESENTATION_SHORT,
                                        )
                                        .changed();
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.presentation,
                                            Presentation::ShortFull,
                                            strings::PRESENTATION_SHORT_FULL,
                                        )
                                        .changed();
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.presentation,
                                            Presentation::Full,
                                            strings::PRESENTATION_FULL,
                                        )
                                        .changed();
                                });
                            ui.end_row();
                            ui.label(strings::FONT_LABEL);
                            ui.horizontal(|ui| {
                                for size in [12, 14, 16] {
                                    changed |= ui
                                        .selectable_value(
                                            &mut self.config.ui.font_size,
                                            size,
                                            size.to_string(),
                                        )
                                        .changed();
                                }
                            });
                            ui.end_row();
                            ui.label(strings::SHOW_LIST_LABEL);
                            changed |= ui.checkbox(&mut self.config.ui.show_list, "").changed();
                            ui.end_row();
                        });
                        ui.separator();
                        ui.heading(strings::SETTINGS_BROWSE);
                        changed |= ui
                            .checkbox(&mut self.config.ui.show_hidden, strings::SHOW_HIDDEN_LABEL)
                            .changed();
                        if ui.button(strings::OPEN_FOLDER).clicked() {
                            folder = true;
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(strings::CACHE_PATH)
                                    .small()
                                    .color(theme::MUTED),
                            );
                            ui.label(
                                RichText::new(self.cache_path.display().to_string())
                                    .small()
                                    .color(theme::TEXT),
                            );
                        });
                        ui.separator();
                        ui.heading(strings::SETTINGS_ABOUT);
                        ui.label(format!(
                            "{} {}",
                            strings::APP_TITLE,
                            env!("CARGO_PKG_VERSION")
                        ));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(strings::LOG_PATH).small().color(theme::MUTED));
                            ui.label(
                                RichText::new(self.log_path.display().to_string())
                                    .small()
                                    .color(theme::TEXT),
                            );
                        });
                        ui.label(
                            RichText::new(strings::FONT_LICENSE)
                                .small()
                                .color(theme::MUTED),
                        );
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button(strings::RESET_DEFAULTS).clicked() {
                        reset = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(strings::CLOSE).clicked() {
                            close = true;
                        }
                    });
                });
            });
        if changed {
            self.apply_config_changes(ctx, &old);
        }
        if reset {
            let hidden_before = self.config.ui.show_hidden;
            self.config = Config::default();
            theme::apply_style(ctx, self.config.ui.font_size);
            self.applied_font = self.config.ui.font_size;
            if let Err(error) = settings::save_config(&self.paths.config_path(), &self.config) {
                tracing::warn!("config reset failed: {error}");
            }
            self.config_dirty_at = None;
            self.engine.set_show_hidden(self.config.ui.show_hidden);
            if hidden_before != self.config.ui.show_hidden {
                self.rescan();
            }
        }
        if folder {
            self.modal = None;
            self.open_folder_dialog();
        }
        if close {
            self.modal = None;
        }
    }

    fn help_modal(&mut self, ctx: &egui::Context) {
        let mut close = false;
        egui::Window::new(strings::HELP)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .min_width(760.0)
            .max_width(760.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(560.0)
                    .show(ui, |ui| {
                        egui::Grid::new("help-grid")
                            .num_columns(5)
                            .striped(true)
                            .min_col_width(72.0)
                            .spacing([18.0, 4.0])
                            .show(ui, |ui| {
                                ui.strong(strings::HELP_COMMAND);
                                ui.strong(strings::HELP_SHORTCUT);
                                ui.strong(strings::HELP_MOUSE_ENTRY);
                                ui.strong(strings::PRESENTATION_SHORT);
                                ui.strong(strings::HELP_ENABLED);
                                ui.end_row();
                                for cmd in Command::ALL {
                                    ui.label(strings::command_full(cmd));
                                    ui.label(strings::command_shortcut(cmd));
                                    ui.label(strings::command_mouse(cmd));
                                    ui.label(strings::command_short(cmd, self.playing));
                                    ui.label(strings::command_when(cmd));
                                    ui.end_row();
                                }
                                ui.label(strings::OPEN_FOLDER);
                                ui.label(strings::HELP_NONE);
                                ui.label(strings::HELP_MOUSE_ONLY);
                                ui.label("—");
                                ui.label("Empty／View");
                                ui.end_row();
                            });
                        ui.separator();
                        ui.heading(strings::HELP_MOUSE);
                        for line in strings::HELP_MOUSE_LINES {
                            ui.label(*line);
                        }
                        ui.separator();
                        ui.label(
                            RichText::new(strings::HELP_AUDIT)
                                .small()
                                .color(theme::MUTED),
                        );
                    });
                ui.separator();
                if ui.button(strings::CLOSE).clicked() {
                    close = true;
                }
            });
        if close {
            self.modal = None;
        }
    }

    fn unsaved_modal(&mut self, ctx: &egui::Context) {
        let action = match &self.modal {
            Some(Modal::ConfirmUnsaved(action)) => action.clone(),
            _ => return,
        };
        let mut save = false;
        let mut discard = false;
        let mut cancel = false;
        egui::Window::new(strings::UNSAVED_TITLE)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .min_width(420.0)
            .max_width(420.0)
            .show(ctx, |ui| {
                ui.label(strings::UNSAVED_BODY);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button(strings::SAVE_AS).clicked() {
                        save = true;
                    }
                    if ui.button(strings::DISCARD).clicked() {
                        discard = true;
                    }
                    if ui.button(strings::CANCEL).clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            self.modal = None;
            self.pending_action = Some(action);
            self.open_save_dialog(ctx);
        } else if discard {
            self.modal = None;
            self.pending_action = None;
            self.history.clear();
            self.snapshot.clear();
            self.execute_action(ctx, action);
        } else if cancel {
            self.modal = None;
            self.pending_action = None;
        }
    }

    fn overwrite_modal(&mut self, ctx: &egui::Context) {
        let (target, encode) = match &self.modal {
            Some(Modal::ConfirmOverwrite { target, encode }) => (target.clone(), *encode),
            _ => return,
        };
        let source = self.source.clone();
        let mut overwrite = false;
        let mut cancel = false;
        egui::Window::new(strings::OVERWRITE_TITLE)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .min_width(460.0)
            .max_width(460.0)
            .show(ctx, |ui| {
                if source.as_ref() == Some(&target) {
                    ui.label(RichText::new(strings::OVERWRITE_SOURCE).color(theme::WARN));
                } else {
                    ui.label(strings::OVERWRITE_OTHER);
                }
                ui.label(
                    RichText::new(target.display().to_string())
                        .small()
                        .color(theme::MUTED),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button(strings::OVERWRITE).clicked() {
                        overwrite = true;
                    }
                    if ui.button(strings::CANCEL).clicked() {
                        cancel = true;
                    }
                });
            });
        if overwrite {
            self.start_saving(target, encode);
        } else if cancel {
            self.modal = None;
            self.reopening_save = Some(target.clone());
            self.spawn_save_dialog(target);
        }
    }

    // -------------------------------------------------------------- misc

    fn preview_for(
        &self,
        path: &Path,
        meta: &SourceMeta,
        ctx: &egui::Context,
    ) -> Option<(egui::TextureHandle, Size, ViewSig)> {
        if self.zoom != Zoom::Fit {
            return None;
        }
        let (tex, size) = self.previews.get(path)?;
        let display = display_size(meta.size, meta.orientation, &[]);
        let ppp = ctx.pixels_per_point();
        let zoom = Self::fit_zoom(display, self.canvas_rect, ppp);
        let target = Size::new(
            ((display.w as f32 * zoom).round() as u32).max(1),
            ((display.h as f32 * zoom).round() as u32).max(1),
        );
        if *size != target {
            return None;
        }
        Some((tex.clone(), *size, ViewSig::Decode { target }))
    }

    fn maybe_prefetch(&mut self, ctx: &egui::Context, now: Instant) {
        if self.zoom != Zoom::Fit
            || self
                .meta
                .as_ref()
                .is_some_and(|meta| meta.capabilities.scalable_render)
            || self.playing
            || self.modal.is_some()
            || self.busy()
            || self.crop.is_some()
        {
            return;
        }
        if self.display_tex.is_none() || self.loading_since.is_some() {
            return;
        }
        let ppp = ctx.pixels_per_point();
        let viewport = Size::new(
            (self.canvas_rect.width() * ppp).round().max(1.0) as u32,
            (self.canvas_rect.height() * ppp).round().max(1.0) as u32,
        );
        if viewport.is_empty() {
            return;
        }
        if viewport != self.preview_viewport {
            self.preview_viewport = viewport;
            self.previews.clear();
            self.prefetch_requested.clear();
        }
        if now.duration_since(self.last_activity) < Duration::from_millis(300) {
            return;
        }
        let Some(index) = self.list_index() else {
            return;
        };
        let mut neighbors = Vec::new();
        if let Some(prev) = index.checked_sub(1) {
            neighbors.push(prev);
        }
        if index + 1 < self.entries.len() {
            neighbors.push(index + 1);
        }
        for neighbor in neighbors {
            let entry = &self.entries[neighbor];
            if entry.format.is_none() || self.previews.contains_key(&entry.path) {
                continue;
            }
            if self.prefetch_requested.contains(&entry.path) {
                continue;
            }
            if self
                .engine
                .try_prefetch(self.gen, entry.path.clone(), viewport)
            {
                self.prefetch_requested.insert(entry.path.clone());
            }
        }
    }

    fn request_repaint(&self, ctx: &egui::Context) {
        if self.playing {
            ctx.request_repaint();
        }
        if self.loading_since.is_some() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        if self.config_dirty_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(at) = self.state_dirty_at {
            let due = at + STATE_DEBOUNCE;
            let now = Instant::now();
            if now >= due {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if self.dialog.is_some() || self.saving {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.status.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if let Some(at) = self.rescan_at {
            let now = Instant::now();
            if now >= at {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(at - now);
            }
        }
        if let Some(at) = self.resize_at {
            let due = at + RESIZE_DEBOUNCE;
            let now = Instant::now();
            if now >= due {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if let Some((_, at)) = &self.render_due {
            let due = *at + RENDER_DEBOUNCE;
            let now = Instant::now();
            if now >= due {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if self.entries.iter().any(|entry| {
            entry
                .fade_start
                .is_some_and(|t| t.elapsed() < Duration::from_millis(200))
        }) {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

impl eframe::App for ViewerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let had_input = ctx.input(|i| {
            !i.events.is_empty() || i.pointer.any_down() || i.smooth_scroll_delta != Vec2::ZERO
        });
        if had_input {
            self.last_activity = now;
        }
        self.handle_close_request(&ctx);
        self.poll_engine(&ctx);
        self.poll_dialogs(&ctx);
        self.handle_drop(&ctx);
        self.handle_keys(&ctx);
        self.sync_animation(now);
        self.update_window_title(&ctx);
        self.fullscreen = ctx
            .input(|i| i.viewport().fullscreen)
            .unwrap_or(self.fullscreen);

        // Focus refresh with a 500 ms debounce (spec §5.3).
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        if focused && !self.last_focused {
            // Debounce focus churn, but do not rescan more than once a minute
            // (spec v1.2 §5.3).
            let throttled = self
                .last_scan
                .is_some_and(|at| now.duration_since(at) < FOCUS_SCAN_THROTTLE);
            if !throttled {
                self.rescan_at = Some(now + Duration::from_millis(500));
            }
        }
        self.last_focused = focused;
        if let Some(at) = self.rescan_at {
            if now >= at {
                self.rescan_at = None;
                self.rescan();
            }
        }

        // Canvas resize debounce. The flag is consumed by `sync_view`; clear
        // it here when there is no image, otherwise `request_repaint` would
        // schedule a frame forever (spec v1.2 §3.8).
        let canvas = ui.max_rect();
        let size = Size::new(
            (canvas.width() * ctx.pixels_per_point()).round().max(1.0) as u32,
            (canvas.height() * ctx.pixels_per_point()).round().max(1.0) as u32,
        );
        if self.last_canvas != Some(size) {
            self.last_canvas = Some(size);
            self.resize_at = Some(now);
        }
        if self.meta.is_none() {
            self.resize_at = None;
        }

        if self.pending_close && !self.busy() && !self.saving && self.modal.is_none() {
            self.finish_close(&ctx);
        }

        #[cfg(debug_assertions)]
        self.capture_prepare();

        self.draw(ui);
        self.maybe_prefetch(&ctx, now);
        self.tick_persistence(now);
        #[cfg(debug_assertions)]
        self.capture_after_draw(&ctx);
        self.request_repaint(&ctx);
    }
}

// ------------------------------------------------------------------ helpers

fn command_button(
    ui: &mut egui::Ui,
    cmd: Command,
    ctxb: CommandContext,
    presentation: Presentation,
    playing: bool,
) -> bool {
    let enabled = cmd.enabled(ctxb);
    let label = match presentation {
        Presentation::Short => strings::command_short(cmd, playing).to_owned(),
        Presentation::ShortFull => format!(
            "{}  {}",
            strings::command_short(cmd, playing),
            strings::command_full(cmd)
        ),
        Presentation::Full => strings::command_full(cmd).to_owned(),
    };
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(label).min_size(Vec2::new(34.0, 24.0)),
    );
    response
        .on_hover_text(strings::command_tooltip(cmd))
        .on_disabled_hover_text(strings::command_tooltip(cmd))
        .clicked()
        && enabled
}

fn upload(
    ctx: &egui::Context,
    name: &str,
    pixels: &[u8],
    size: Size,
    linear: bool,
) -> Option<egui::TextureHandle> {
    if size.w == 0 || size.h == 0 {
        return None;
    }
    let expected = size.area() as usize * 4;
    if pixels.len() < expected {
        return None;
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [size.w as usize, size.h as usize],
        &pixels[..expected],
    );
    Some(ctx.load_texture(
        name.to_owned(),
        image,
        if linear {
            egui::TextureOptions::LINEAR
        } else {
            egui::TextureOptions::NEAREST
        },
    ))
}

fn thumb_key_for(path: &Path) -> Option<ThumbKey> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some(ThumbKey {
        path: path.to_path_buf(),
        px: ThumbKey::PX,
        mtime,
        size: meta.len(),
        schema: ThumbKey::SCHEMA,
    })
}

fn thumb_reason(error: &ViewerError) -> String {
    match error {
        ViewerError::Unavailable { component, hint } if *hint == "install" => {
            format!("缺少 {component}")
        }
        ViewerError::Unavailable { component, hint } if hint.starts_with("feature:") => {
            format!("此 build 未包含 {component}")
        }
        ViewerError::Unavailable { component, .. } => format!("此版本尚未支援 {component}"),
        ViewerError::Unsupported { detail, .. } => format!("不支援的變體（{detail}）"),
        ViewerError::Corrupt { .. } => "檔案損壞".to_owned(),
        ViewerError::ResourceLimit { .. } => "影像過大".to_owned(),
        ViewerError::Io { .. } => "無法讀取".to_owned(),
        ViewerError::External { .. } => "外部工具失敗".to_owned(),
        ViewerError::Internal { .. } => "解碼器內部錯誤".to_owned(),
    }
}

fn truncate_name(name: &str, width: f32, font_size: f32) -> String {
    let max_chars = ((width / (font_size * 0.58)).floor() as usize).max(1);
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return name.to_owned();
    }
    let mut out: String = chars[..max_chars.saturating_sub(1)].iter().collect();
    out.push('…');
    out
}

fn paint_checker(painter: &egui::Painter, canvas: ERect, image: ERect) {
    let clip = image.intersect(canvas);
    if !clip.is_positive() {
        return;
    }
    painter.rect_filled(clip, CornerRadius::ZERO, theme::CHECK_A);
    let start_x = image.min.x + ((clip.min.x - image.min.x) / CHECKER).floor() * CHECKER;
    let start_y = image.min.y + ((clip.min.y - image.min.y) / CHECKER).floor() * CHECKER;
    let mut y = start_y;
    let mut row = 0;
    while y < clip.max.y {
        let mut x = start_x;
        let mut col = 0;
        while x < clip.max.x {
            if (row + col) % 2 == 0 {
                let cell = ERect::from_min_size(egui::pos2(x, y), Vec2::splat(CHECKER));
                let visible = cell.intersect(clip);
                if visible.is_positive() {
                    painter.rect_filled(visible, CornerRadius::ZERO, theme::CHECK_B);
                }
            }
            x += CHECKER;
            col += 1;
        }
        y += CHECKER;
        row += 1;
    }
}

fn hit_handle(selection: ERect, pos: egui::Pos2) -> Option<Handle> {
    let r = 7.0;
    for (handle, p) in handle_points(selection) {
        if (pos - p).length() <= r {
            return Some(handle);
        }
    }
    None
}

fn handle_points(selection: ERect) -> Vec<(Handle, egui::Pos2)> {
    let c = selection.center();
    vec![
        (Handle::TL, selection.left_top()),
        (Handle::T, egui::pos2(c.x, selection.top())),
        (Handle::TR, selection.right_top()),
        (Handle::R, egui::pos2(selection.right(), c.y)),
        (Handle::BR, selection.right_bottom()),
        (Handle::B, egui::pos2(c.x, selection.bottom())),
        (Handle::BL, selection.left_bottom()),
        (Handle::L, egui::pos2(selection.left(), c.y)),
    ]
}

fn handle_cursor(handle: Handle) -> egui::CursorIcon {
    match handle {
        Handle::TL | Handle::BR => egui::CursorIcon::ResizeNwSe,
        Handle::TR | Handle::BL => egui::CursorIcon::ResizeNeSw,
        Handle::T | Handle::B => egui::CursorIcon::ResizeVertical,
        Handle::L | Handle::R => egui::CursorIcon::ResizeHorizontal,
        Handle::Move => egui::CursorIcon::Move,
        Handle::New => egui::CursorIcon::Crosshair,
    }
}

fn ctx_cursor(response: &egui::Response, icon: egui::CursorIcon) {
    response.ctx.set_cursor_icon(icon);
}

fn drag_rect(
    drag: &CropDrag,
    current: (f32, f32),
    ratio: Option<f32>,
    display: Size,
    original: Size,
) -> Rect {
    let clamp = |p: (f32, f32)| {
        (
            p.0.clamp(0.0, display.w as f32),
            p.1.clamp(0.0, display.h as f32),
        )
    };
    let start = clamp(drag.start);
    let current = clamp(current);
    let min_x = start.0.min(current.0);
    let min_y = start.1.min(current.1);
    let max_x = start.0.max(current.0);
    let max_y = start.1.max(current.1);
    if drag.handle == Handle::Move {
        if let Some(start_rect) = drag.start_rect {
            let dx = (current.0 - drag.start.0).round() as i64;
            let dy = (current.1 - drag.start.1).round() as i64;
            let x = (i64::from(start_rect.x) + dx)
                .clamp(0, i64::from(display.w.saturating_sub(start_rect.w)))
                as u32;
            let y = (i64::from(start_rect.y) + dy)
                .clamp(0, i64::from(display.h.saturating_sub(start_rect.h)))
                as u32;
            return Rect::new(x, y, start_rect.w, start_rect.h);
        }
    }
    if drag.handle != Handle::New {
        if let Some(start_rect) = drag.start_rect {
            return resized_rect(start_rect, drag.handle, current, ratio, display);
        }
    }
    let mut rect = Rect::new(
        min_x.floor() as u32,
        min_y.floor() as u32,
        (max_x - min_x).ceil().max(1.0) as u32,
        (max_y - min_y).ceil().max(1.0) as u32,
    );
    if let Some(value) = ratio {
        rect = constrain_rect(rect, display, CropRatio::Free, original, Some(value));
    } else {
        rect = rect.clamped_to(display);
    }
    rect
}

fn resized_rect(
    start: Rect,
    handle: Handle,
    current: (f32, f32),
    ratio: Option<f32>,
    display: Size,
) -> Rect {
    if let Some(value) = ratio {
        if matches!(handle, Handle::TL | Handle::TR | Handle::BL | Handle::BR) {
            // Corner handles anchor the opposite corner (spec §6.4).
            let (ax, ay) = match handle {
                Handle::TL => (start.right() as f32, start.bottom() as f32),
                Handle::TR => (start.x as f32, start.bottom() as f32),
                Handle::BL => (start.right() as f32, start.y as f32),
                _ => (start.x as f32, start.y as f32),
            };
            let dir_x = if current.0 >= ax { 1.0 } else { -1.0 };
            let dir_y = if current.1 >= ay { 1.0 } else { -1.0 };
            let mut w = (current.0 - ax).abs().max(1.0);
            let mut h = (current.1 - ay).abs().max(1.0);
            if w / h > value {
                w = h * value;
            } else {
                h = w / value;
            }
            let max_w = if dir_x > 0.0 {
                display.w as f32 - ax
            } else {
                ax
            }
            .max(1.0);
            let max_h = if dir_y > 0.0 {
                display.h as f32 - ay
            } else {
                ay
            }
            .max(1.0);
            let scale = (max_w / w).min(max_h / h).min(1.0);
            w *= scale;
            h *= scale;
            let x = if dir_x > 0.0 { ax } else { ax - w };
            let y = if dir_y > 0.0 { ay } else { ay - h };
            return Rect::new(
                x.floor().max(0.0) as u32,
                y.floor().max(0.0) as u32,
                w.ceil().max(1.0) as u32,
                h.ceil().max(1.0) as u32,
            )
            .clamped_to(display);
        }
    }
    let mut x0 = start.x as f32;
    let mut y0 = start.y as f32;
    let mut x1 = start.right() as f32;
    let mut y1 = start.bottom() as f32;
    match handle {
        Handle::TL => {
            x0 = current.0;
            y0 = current.1;
        }
        Handle::TR => {
            x1 = current.0;
            y0 = current.1;
        }
        Handle::BL => {
            x0 = current.0;
            y1 = current.1;
        }
        Handle::BR => {
            x1 = current.0;
            y1 = current.1;
        }
        Handle::L => x0 = current.0,
        Handle::R => x1 = current.0,
        Handle::T => y0 = current.1,
        Handle::B => y1 = current.1,
        _ => {}
    }
    x0 = x0.clamp(0.0, display.w as f32);
    y0 = y0.clamp(0.0, display.h as f32);
    x1 = x1.clamp(x0 + 1.0, display.w as f32);
    y1 = y1.clamp(y0 + 1.0, display.h as f32);
    let mut rect = Rect::new(
        x0.floor() as u32,
        y0.floor() as u32,
        (x1 - x0).ceil().max(1.0) as u32,
        (y1 - y0).ceil().max(1.0) as u32,
    );
    if let Some(value) = ratio {
        rect = refit_ratio(rect, value, display, display);
    }
    rect
}

/// Rebuild `rect` around its centre with the requested aspect ratio.
fn refit_ratio(rect: Rect, ratio: f32, display: Size, _original: Size) -> Rect {
    let ratio = ratio.max(0.0001);
    let cx = rect.x as f32 + rect.w as f32 / 2.0;
    let cy = rect.y as f32 + rect.h as f32 / 2.0;
    let mut w = rect.w as f32;
    let mut h = w / ratio;
    if h > rect.h as f32 {
        h = rect.h as f32;
        w = h * ratio;
    }
    let max_w = 2.0 * cx.min(display.w as f32 - cx);
    let max_h = 2.0 * cy.min(display.h as f32 - cy);
    if w > max_w {
        w = max_w;
        h = w / ratio;
    }
    if h > max_h {
        h = max_h;
        w = h * ratio;
    }
    w = w.max(1.0);
    h = h.max(1.0);
    let x = (cx - w / 2.0).clamp(0.0, display.w as f32 - w);
    let y = (cy - h / 2.0).clamp(0.0, display.h as f32 - h);
    Rect::new(
        x.floor() as u32,
        y.floor() as u32,
        w.ceil().max(1.0) as u32,
        h.ceil().max(1.0) as u32,
    )
}

fn constrain_rect(
    rect: Rect,
    display: Size,
    ratio: CropRatio,
    original: Size,
    ratio_override: Option<f32>,
) -> Rect {
    let rect = rect.clamped_to(display);
    let value = ratio_override.or_else(|| ratio.value(original));
    match value {
        Some(value) => refit_ratio(rect, value, display, original),
        None => rect,
    }
}

// ------------------------------------------------------------------ startup

pub fn run(path: Option<PathBuf>) -> i32 {
    let paths = Paths::from_env();
    let _log = settings::init_logging(&paths);
    let config_loaded = settings::load_config(&paths.config_path());
    let state_loaded = settings::load_state(&paths.state_path());
    if let Some(warning) = &state_loaded.warning {
        tracing::warn!("state: {warning:?}");
    }
    let config = config_loaded.value;
    let state = state_loaded.value.pruned();
    let warning = config_loaded.warning.map(|warning| match warning {
        settings::LoadWarning::Corrupt { backup } => strings::config_corrupt(&backup),
        settings::LoadWarning::Unreadable { path, kind } => strings::config_unreadable(&path, kind),
    });
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([state.window.width as f32, state.window.height as f32])
        .with_min_inner_size([settings::MIN_WINDOW.0 as f32, settings::MIN_WINDOW.1 as f32])
        .with_title(strings::APP_TITLE);
    if state.window.maximized {
        viewport = viewport.with_maximized(true);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let result = eframe::run_native(
        "image-viewer",
        options,
        Box::new(move |cc| {
            let mut app = ViewerApp::new(cc, paths, config, state, path);
            if let Some(warning) = warning {
                app.status = Some(StatusMsg {
                    text: warning,
                    until: Instant::now() + STATUS_TTL,
                    accent: true,
                });
            }
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }),
    );
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("無法啟動影像檢視器：{error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_zoom_never_exceeds_limits() {
        let rect = ERect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(800.0, 600.0));
        let z = ViewerApp::fit_zoom(Size::new(1600, 1200), rect, 1.0);
        assert!((z - 0.5).abs() < 1e-6);
        let z = ViewerApp::fit_zoom(Size::new(1, 1), rect, 1.0);
        assert!(z <= MAX_ZOOM);
    }

    #[test]
    fn one_by_one_fit_is_actual_size() {
        let rect = ERect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(800.0, 600.0));
        assert_eq!(ViewerApp::fit_zoom(Size::new(1, 1), rect, 1.0), 1.0);
    }

    #[test]
    fn new_drag_builds_a_clamped_selection() {
        let drag = CropDrag {
            handle: Handle::New,
            start_rect: None,
            start: (10.0, 10.0),
            moved: true,
        };
        let rect = drag_rect(
            &drag,
            (50.0, 40.0),
            None,
            Size::new(100, 100),
            Size::new(100, 100),
        );
        assert_eq!(rect, Rect::new(10, 10, 40, 30));
        let outside = drag_rect(
            &drag,
            (-20.0, 200.0),
            None,
            Size::new(100, 100),
            Size::new(100, 100),
        );
        assert_eq!(outside, Rect::new(0, 10, 10, 90));
    }

    #[test]
    fn move_translates_without_resizing() {
        let drag = CropDrag {
            handle: Handle::Move,
            start_rect: Some(Rect::new(10, 10, 30, 20)),
            start: (20.0, 20.0),
            moved: true,
        };
        let rect = drag_rect(
            &drag,
            (30.0, 25.0),
            None,
            Size::new(100, 100),
            Size::new(100, 100),
        );
        assert_eq!(rect, Rect::new(20, 15, 30, 20));
        let clamped = drag_rect(
            &drag,
            (500.0, 500.0),
            None,
            Size::new(100, 100),
            Size::new(100, 100),
        );
        assert_eq!(clamped, Rect::new(70, 80, 30, 20));
    }

    #[test]
    fn ratio_corner_anchors_the_opposite_corner() {
        let rect = resized_rect(
            Rect::new(10, 10, 30, 20),
            Handle::BR,
            (60.0, 30.0),
            Some(1.0),
            Size::new(100, 100),
        );
        assert_eq!((rect.x, rect.y), (10, 10));
        assert_eq!(rect.w, rect.h);
    }

    #[test]
    fn handle_resize_keeps_a_pixel_minimum() {
        let rect = resized_rect(
            Rect::new(10, 10, 30, 20),
            Handle::BR,
            (-5.0, -5.0),
            None,
            Size::new(100, 100),
        );
        assert!(rect.w >= 1 && rect.h >= 1);
        assert!(rect.right() <= 100 && rect.bottom() <= 100);
    }

    #[test]
    fn ratio_lock_applies_to_constrain() {
        let original = Size::new(4, 2);
        assert_eq!(CropRatio::Original.value(original), Some(2.0));
        let rect = constrain_rect(
            Rect::new(10, 10, 40, 10),
            Size::new(100, 100),
            CropRatio::Square,
            original,
            None,
        );
        let ratio = rect.w as f32 / rect.h.max(1) as f32;
        assert!((ratio - 1.0).abs() < 0.2, "{ratio}");
    }

    #[test]
    fn ratio_reflow_stays_inside() {
        let display = Size::new(100, 100);
        let rect = Rect::new(10, 10, 40, 30);
        let out = refit_ratio(rect, 1.0, display, display);
        assert!(out.w as f32 / out.h as f32 - 1.0 < 0.1);
        assert!(out.right() <= display.w && out.bottom() <= display.h);
    }

    #[test]
    fn tile_full_rect_covers_display() {
        let display = Size::new(1000, 700);
        let first = render::tile_full_rect(display, TileKey { x: 0, y: 0 });
        assert_eq!((first.x, first.y, first.w, first.h), (0, 0, 512, 512));
        let last = render::tile_full_rect(display, TileKey { x: 1, y: 1 });
        assert_eq!(last.right(), 1000);
        assert_eq!(last.bottom(), 700);
    }

    #[test]
    fn name_truncation_adds_ellipsis() {
        let short = truncate_name("a.png", 500.0, 14.0);
        assert_eq!(short, "a.png");
        let long = truncate_name("abcdefghijklmnop.png", 40.0, 14.0);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn thumb_key_uses_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, b"x").unwrap();
        let key = thumb_key_for(&path).unwrap();
        assert_eq!(key.px, 256);
        assert_eq!(key.size, 1);
    }
}
