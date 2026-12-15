//! Throwaway GPUI vertical-slice prototype (wayfinder ticket #42).
//!
//! Not product code. The goal is to find out whether gpui 0.3.0 + gpui-base
//! can carry the image viewer's dark shell, list, settings/modal controls and
//! a RenderImage/canvas image view on a real WSLg window.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::base::{
    Button, Checkbox, CheckboxIndicator, CheckboxState, Dialog, DialogPopup, Input, Select,
    VirtualListScrollHandle, v_virtual_list,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::images::ImageEntry;

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 16.0;
const RAIL_WIDTH: f32 = 228.0;
const STATUS_HEIGHT: f32 = 26.0;
const CHECKER: f32 = 16.0;
const CARD: u32 = 0x242424;
const CARD_HOVER: u32 = 0x2a2a2a;
const PANEL: u32 = 0x1e1e1e;
const BG: u32 = 0x141414;
const TEXT: u32 = 0xd8d8d8;
const MUTED: u32 = 0x8f8f8f;
const ACCENT: u32 = 0x4a9eff;
const ERROR_BG: u32 = 0x3a1c1c;
const WARN: u32 = 0xe0a040;
const CHECK_A: u32 = 0x1b1b1b;
const CHECK_B: u32 = 0x242424;
static RENDER_COUNT: AtomicU64 = AtomicU64::new(0);

pub fn render_count() -> u64 {
    RENDER_COUNT.load(Ordering::Relaxed)
}

const SHORT_TAGS: [&str; 16] = [
    "Open", "<", ">", "+", "-", "Fit", "1:1", "R>", "R<", "Crop", "Undo", "Save", "Full", "List",
    "?", "Set",
];
const FULL_LABELS: [&str; 16] = [
    "開啟檔案",
    "上一張",
    "下一張",
    "放大",
    "縮小",
    "適合視窗",
    "實際大小 100%",
    "順時針旋轉",
    "逆時針旋轉",
    "裁切",
    "復原",
    "另存新檔",
    "全螢幕",
    "目錄清單",
    "快捷鍵說明",
    "設定",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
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
    pub const ALL: [Cmd; 16] = [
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

    fn short(self) -> &'static str {
        SHORT_TAGS[self as usize]
    }

    fn full(self) -> &'static str {
        FULL_LABELS[self as usize]
    }

    fn label(self, presentation: Presentation) -> String {
        match presentation {
            Presentation::Short => self.short().to_owned(),
            Presentation::ShortFull => format!("{}  {}", self.short(), self.full()),
            Presentation::Full => self.full().to_owned(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Density {
    S,
    M,
    L,
}

impl Density {
    fn thumbnail_px(self) -> f32 {
        match self {
            Density::S => 56.0,
            Density::M => 80.0,
            Density::L => 112.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Presentation {
    Short,
    ShortFull,
    Full,
}

impl Presentation {
    fn label(self) -> &'static str {
        match self {
            Presentation::Short => "短標籤",
            Presentation::ShortFull => "短＋完整",
            Presentation::Full => "只有完整",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zoom {
    Fit,
    Custom(f32),
}

#[derive(Clone, Copy)]
enum DragState {
    Pan { last: Point<Pixels> },
    CropNew { anchor: (f32, f32) },
    CropMove {
        start_image: (f32, f32),
        start_rect: CropRect,
    },
    CropHandle {
        handle: Handle,
        start_image: (f32, f32),
        start_rect: CropRect,
    },
}

#[derive(Clone, Copy, Debug)]
struct CropRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CropField {
    X,
    Y,
    W,
    H,
}

#[derive(Clone, Copy)]
struct FieldDrag {
    field: CropField,
    start_pos: Point<Pixels>,
    start_rect: CropRect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectKind {
    Density,
    Presentation,
    FontSize,
}

actions!(proto_slice, [
    FitImage,
    ActualSize,
    ZoomIn,
    ZoomOut,
    PrevImage,
    NextImage,
    ToggleCrop,
    ToggleSettings,
    ToggleList,
    ToggleFullscreen,
    ToggleBanner,
    EscapeCurrent,
    ApplyCropSelection
]);

pub fn bind_keys(cx: &mut App) {
    let view = Some("Proto && !Crop && !Modal && !Input");
    cx.bind_keys([
        KeyBinding::new("f", FitImage, view),
        KeyBinding::new("1", ActualSize, view),
        KeyBinding::new("=", ZoomIn, view),
        KeyBinding::new("+", ZoomIn, view),
        KeyBinding::new("-", ZoomOut, view),
        KeyBinding::new("left", PrevImage, view),
        KeyBinding::new("right", NextImage, view),
        KeyBinding::new("c", ToggleCrop, view),
        KeyBinding::new("ctrl-b", ToggleList, view),
        KeyBinding::new("f11", ToggleFullscreen, view),
        KeyBinding::new("ctrl-,", ToggleSettings, view),
        KeyBinding::new("b", ToggleBanner, view),
        KeyBinding::new("escape", EscapeCurrent, Some("Proto && !Modal")),
        KeyBinding::new("enter", ApplyCropSelection, Some("Proto && Crop")),
    ]);
}

pub struct ProtoApp {
    entries: Vec<ImageEntry>,
    selected: usize,
    zoom: Zoom,
    pan: Point<Pixels>,
    show_list: bool,
    show_hidden: bool,
    banner_visible: bool,
    status: Option<String>,
    density: Density,
    presentation: Presentation,
    font_size: u32,
    root_focus: FocusHandle,
    modal_focus: FocusHandle,
    canvas_bounds: Rc<RefCell<Bounds<Pixels>>>,
    list_scroll: VirtualListScrollHandle,
    drag: Option<DragState>,
    settings_open: bool,
    open_select: Option<SelectKind>,
    density_focus: FocusHandle,
    presentation_focus: FocusHandle,
    font_focus: FocusHandle,
    crop: Option<CropRect>,
    field_drag: Option<FieldDrag>,
    input_x: Entity<InputState>,
    input_y: Entity<InputState>,
    input_w: Entity<InputState>,
    input_h: Entity<InputState>,
    subscriptions: Vec<Subscription>,
}

impl ProtoApp {
    pub fn new(
        entries: Vec<ImageEntry>,
        input_x: Entity<InputState>,
        input_y: Entity<InputState>,
        input_w: Entity<InputState>,
        input_h: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = ProtoApp {
            entries,
            selected: 0,
            zoom: Zoom::Fit,
            pan: point(px(0.), px(0.)),
            show_list: true,
            show_hidden: false,
            banner_visible: false,
            status: None,
            density: Density::M,
            presentation: Presentation::Short,
            font_size: 14,
            root_focus: cx.focus_handle(),
            modal_focus: cx.focus_handle(),
            canvas_bounds: Rc::new(RefCell::new(Bounds::new(
                point(px(0.), px(0.)),
                size(px(0.), px(0.)),
            ))),
            list_scroll: VirtualListScrollHandle::new(),
            drag: None,
            settings_open: false,
            open_select: None,
            density_focus: cx.focus_handle(),
            presentation_focus: cx.focus_handle(),
            font_focus: cx.focus_handle(),
            crop: None,
            field_drag: None,
            input_x,
            input_y,
            input_w,
            input_h,
            subscriptions: Vec::new(),
        };
        let inputs = [
            this.input_x.clone(),
            this.input_y.clone(),
            this.input_w.clone(),
            this.input_h.clone(),
        ];
        for input in inputs {
            let subscription = cx.subscribe(&input, |this, _input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.crop_from_inputs(cx);
                }
            });
            this.subscriptions.push(subscription);
        }
        this
    }

    pub fn initial_focus(&self) -> FocusHandle {
        self.root_focus.clone()
    }

    fn current_image(&self) -> Option<&ImageEntry> {
        self.entries.get(self.selected)
    }

    fn current_dims(&self) -> Option<(u32, u32)> {
        self.current_image().map(|image| (image.width, image.height))
    }

    fn canvas_bounds(&self) -> Bounds<Pixels> {
        *self.canvas_bounds.borrow()
    }

    fn row_height(&self) -> f32 {
        self.density.thumbnail_px() + 8.0
    }

    fn show_list(&self) -> bool {
        self.show_list
    }

    fn focus_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.root_focus.focus(window, cx);
    }

    fn command_enabled(&self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Prev => self.selected > 0,
            Cmd::Next => self.selected + 1 < self.entries.len(),
            Cmd::Undo | Cmd::SaveAs => false,
            _ => true,
        }
    }

    fn select_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop.is_some() || index >= self.entries.len() || index == self.selected {
            return;
        }
        self.selected = index;
        self.zoom = Zoom::Fit;
        self.pan = point(px(0.), px(0.));
        self.status = None;
        self.list_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        self.focus_root(window, cx);
        cx.notify();
    }

    fn show_placeholder(&mut self, cmd: Cmd, cx: &mut Context<Self>) {
        self.status = Some(format!("原型未接上：{}", cmd.full()));
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = true;
        self.open_select = None;
        self.modal_focus.focus(window, cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.open_select = None;
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    fn enter_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crop.is_some() {
            return;
        }
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        if width < 2 || height < 2 {
            return;
        }
        self.zoom = Zoom::Fit;
        self.pan = point(px(0.), px(0.));
        self.drag = None;
        self.field_drag = None;
        self.status = None;
        self.crop = Some(initial_crop(width, height));
        self.focus_root(window, cx);
        self.sync_crop_inputs(window, cx);
        cx.notify();
    }

    fn leave_crop(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        status: Option<String>,
    ) {
        self.crop = None;
        self.drag = None;
        self.field_drag = None;
        self.status = status;
        self.focus_root(window, cx);
        cx.notify();
    }

    fn cancel_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_crop(window, cx, None);
    }

    fn apply_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_crop(window, cx, Some("已套用裁切（原型不寫檔）".to_owned()));
    }

    fn crop_from_inputs(&mut self, cx: &mut Context<Self>) {
        let Some(current) = self.crop else {
            return;
        };
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let image_w = width as f32;
        let image_h = height as f32;
        let wanted_w = parse_crop_number(&self.input_w, cx)
            .map(|value| value as f32)
            .unwrap_or(current.w);
        let wanted_h = parse_crop_number(&self.input_h, cx)
            .map(|value| value as f32)
            .unwrap_or(current.h);
        let w = wanted_w.clamp(1.0, image_w);
        let h = wanted_h.clamp(1.0, image_h);
        let wanted_x = parse_crop_number(&self.input_x, cx)
            .map(|value| value as f32)
            .unwrap_or(current.x);
        let wanted_y = parse_crop_number(&self.input_y, cx)
            .map(|value| value as f32)
            .unwrap_or(current.y);
        let x = wanted_x.clamp(0.0, (image_w - w).max(0.0));
        let y = wanted_y.clamp(0.0, (image_h - h).max(0.0));
        self.crop = Some(CropRect { x, y, w, h });
        cx.notify();
    }

    fn sync_crop_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rect) = self.crop else {
            return;
        };
        let values = [
            rect.x.round().max(0.0) as u32,
            rect.y.round().max(0.0) as u32,
            rect.w.round().max(1.0) as u32,
            rect.h.round().max(1.0) as u32,
        ];
        let inputs = [
            self.input_x.clone(),
            self.input_y.clone(),
            self.input_w.clone(),
            self.input_h.clone(),
        ];
        for (input, value) in inputs.into_iter().zip(values) {
            let text = value.to_string();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }

    fn begin_field_drag(
        &mut self,
        field: CropField,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rect) = self.crop else {
            return;
        };
        self.field_drag = Some(FieldDrag {
            field,
            start_pos: event.position,
            start_rect: rect,
        });
        self.focus_root(window, cx);
        cx.notify();
    }

    fn update_field_drag(
        &mut self,
        drag: FieldDrag,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let image_w = width as f32;
        let image_h = height as f32;
        let delta = ((position.x.as_f32() - drag.start_pos.x.as_f32()) * 0.5).round();
        let mut rect = drag.start_rect;
        match drag.field {
            CropField::X => {
                rect.x = (drag.start_rect.x + delta).clamp(0.0, (image_w - rect.w).max(0.0));
            }
            CropField::Y => {
                rect.y = (drag.start_rect.y + delta).clamp(0.0, (image_h - rect.h).max(0.0));
            }
            CropField::W => {
                rect.w = (drag.start_rect.w + delta).clamp(1.0, (image_w - rect.x).max(1.0));
            }
            CropField::H => {
                rect.h = (drag.start_rect.h + delta).clamp(1.0, (image_h - rect.y).max(1.0));
            }
        }
        self.crop = Some(rect);
        self.sync_crop_inputs(window, cx);
        cx.notify();
    }

    fn crop_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(crop) = self.crop else {
            return;
        };
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let scale = window.scale_factor();
        let image_rect = image_rect_for(width, height, self.zoom, self.pan, bounds, scale);
        if !image_rect.contains(&event.position) {
            return;
        }
        let point = screen_to_image(event.position, image_rect, width, height);
        let selection = crop_screen_rect(crop, image_rect, width, height);
        if let Some(handle) = handle_at(selection, event.position) {
            self.drag = Some(DragState::CropHandle {
                handle,
                start_image: point,
                start_rect: crop,
            });
        } else if selection.contains(&event.position) {
            self.drag = Some(DragState::CropMove {
                start_image: point,
                start_rect: crop,
            });
        } else {
            self.drag = Some(DragState::CropNew { anchor: point });
        }
        cx.notify();
    }

    fn update_crop_drag(
        &mut self,
        drag: DragState,
        event: &MouseMoveEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let scale = window.scale_factor();
        let image_rect = image_rect_for(width, height, self.zoom, self.pan, bounds, scale);
        let point = screen_to_image(event.position, image_rect, width, height);
        match drag {
            DragState::CropNew { anchor } => {
                self.crop = Some(crop_from_points(anchor, point, width, height));
            }
            DragState::CropMove {
                start_image,
                start_rect,
            } => {
                let dx = point.0 - start_image.0;
                let dy = point.1 - start_image.1;
                let max_x = (width as f32 - start_rect.w).max(0.0);
                let max_y = (height as f32 - start_rect.h).max(0.0);
                self.crop = Some(CropRect {
                    x: (start_rect.x + dx).clamp(0.0, max_x).round(),
                    y: (start_rect.y + dy).clamp(0.0, max_y).round(),
                    w: start_rect.w,
                    h: start_rect.h,
                });
            }
            DragState::CropHandle {
                handle,
                start_image,
                start_rect,
            } => {
                let _ = start_image;
                self.crop = Some(resize_crop(start_rect, handle, point, width, height));
            }
            DragState::Pan { .. } => return,
        }
        self.sync_crop_inputs(window, cx);
        cx.notify();
    }

    fn run_command(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            Cmd::Prev => {
                if self.selected > 0 {
                    self.select_index(self.selected - 1, window, cx);
                }
            }
            Cmd::Next => {
                if self.selected + 1 < self.entries.len() {
                    self.select_index(self.selected + 1, window, cx);
                }
            }
            Cmd::ZoomIn => self.zoom_by(1.1, window, cx),
            Cmd::ZoomOut => self.zoom_by(1.0 / 1.1, window, cx),
            Cmd::Fit => {
                self.zoom = Zoom::Fit;
                self.pan = point(px(0.), px(0.));
                self.status = None;
                cx.notify();
            }
            Cmd::Actual => {
                self.zoom = Zoom::Custom(1.0);
                self.status = None;
                self.clamp_pan_for_current(window);
                cx.notify();
            }
            Cmd::Fullscreen => {
                window.toggle_fullscreen();
            }
            Cmd::ToggleList => {
                self.show_list = !self.show_list;
                if self.show_list {
                    self.list_scroll
                        .scroll_to_item(self.selected, ScrollStrategy::Nearest);
                }
                cx.notify();
            }
            Cmd::Settings => self.open_settings(window, cx),
            Cmd::Open | Cmd::RotateCw | Cmd::RotateCcw | Cmd::Help => {
                self.show_placeholder(cmd, cx);
            }
            Cmd::Crop => self.enter_crop(window, cx),
            Cmd::Undo | Cmd::SaveAs => {}
        }
    }

    fn clamp_pan_for_current(&mut self, window: &mut Window) {
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        if width == 0 || height == 0 {
            return;
        }
        let bounds = self.canvas_bounds();
        let scale = window.scale_factor();
        let zoom = zoom_for(self.zoom, width, height, bounds, scale);
        clamp_pan(
            &mut self.pan,
            width,
            height,
            bounds,
            scale,
            zoom,
        );
    }

    fn zoom_by(&mut self, factor: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let bounds = self.canvas_bounds();
        if bounds.size.width.as_f32() <= 1.0 || bounds.size.height.as_f32() <= 1.0 {
            return;
        }
        let scale = window.scale_factor();
        let old_zoom = zoom_for(self.zoom, width, height, bounds, scale);
        let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom_at_anchor(width, height, bounds, scale, new_zoom, bounds.center(), cx);
    }

    fn zoom_at_anchor(
        &mut self,
        width: u32,
        height: u32,
        bounds: Bounds<Pixels>,
        scale: f32,
        new_zoom: f32,
        anchor: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let old_rect = image_rect_for(width, height, self.zoom, self.pan, bounds, scale);
        let rel_x = if old_rect.size.width.as_f32() > 0.0 {
            ((anchor.x.as_f32() - old_rect.origin.x.as_f32()) / old_rect.size.width.as_f32()).clamp(0.0, 1.0)
        } else {
            0.5
        };
        let rel_y = if old_rect.size.height.as_f32() > 0.0 {
            ((anchor.y.as_f32() - old_rect.origin.y.as_f32()) / old_rect.size.height.as_f32()).clamp(0.0, 1.0)
        } else {
            0.5
        };
        self.zoom = Zoom::Custom(new_zoom);
        let new_w = width as f32 * new_zoom / scale;
        let new_h = height as f32 * new_zoom / scale;
        let new_min_x = anchor.x.as_f32() - rel_x * new_w;
        let new_min_y = anchor.y.as_f32() - rel_y * new_h;
        let center_x = bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0;
        let center_y = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0;
        self.pan = point(
            px(new_min_x + new_w / 2.0 - center_x),
            px(new_min_y + new_h / 2.0 - center_y),
        );
        clamp_pan(&mut self.pan, width, height, bounds, scale, new_zoom);
        cx.notify();
    }

    fn on_canvas_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !bounds.contains(&event.position) {
            return;
        }
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        if width == 0 || height == 0 {
            return;
        }
        self.focus_root(window, cx);
        if self.crop.is_some() {
            if event.button == MouseButton::Left {
                self.crop_mouse_down(event, bounds, window, cx);
            }
            return;
        }
        if event.click_count == 2 {
            self.zoom = match self.zoom {
                Zoom::Fit => Zoom::Custom(1.0),
                _ => Zoom::Fit,
            };
            self.pan = point(px(0.), px(0.));
            self.clamp_pan_for_current(window);
            cx.notify();
            return;
        }
        if matches!(event.button, MouseButton::Left | MouseButton::Middle) {
            self.drag = Some(DragState::Pan {
                last: event.position,
            });
        }
        cx.notify();
    }

    fn on_canvas_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field_drag) = self.field_drag {
            if event.pressed_button.is_none() {
                self.field_drag = None;
                cx.notify();
                return;
            }
            self.update_field_drag(field_drag, event.position, window, cx);
            return;
        }
        if event.pressed_button.is_none() {
            if self.drag.take().is_some() {
                cx.notify();
            }
            return;
        }
        if self.crop.is_some() {
            if let Some(drag) = self.drag {
                self.update_crop_drag(drag, event, bounds, window, cx);
            }
            return;
        }
        let Some(DragState::Pan { last }) = self.drag else {
            return;
        };
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let dx = event.position.x.as_f32() - last.x.as_f32();
        let dy = event.position.y.as_f32() - last.y.as_f32();
        self.pan = point(px(self.pan.x.as_f32() + dx), px(self.pan.y.as_f32() + dy));
        self.drag = Some(DragState::Pan {
            last: event.position,
        });
        let scale = window.scale_factor();
        let zoom = zoom_for(self.zoom, width, height, bounds, scale);
        clamp_pan(&mut self.pan, width, height, bounds, scale, zoom);
        cx.notify();
    }

    fn on_canvas_mouse_up(&mut self, cx: &mut Context<Self>) {
        let had_drag = self.drag.take().is_some();
        let had_field_drag = self.field_drag.take().is_some();
        if had_drag || had_field_drag {
            cx.notify();
        }
    }

    fn on_canvas_scroll(
        &mut self,
        event: &ScrollEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !bounds.contains(&event.position) || self.settings_open || self.crop.is_some() {
            return;
        }
        let Some((width, height)) = self.current_dims() else {
            return;
        };
        let delta = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => pixels.y.as_f32() / 40.0,
        };
        if delta == 0.0 {
            return;
        }
        let scale = window.scale_factor();
        let old_zoom = zoom_for(self.zoom, width, height, bounds, scale);
        let new_zoom = (old_zoom * 1.1_f32.powf(delta)).clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom_at_anchor(
            width,
            height,
            bounds,
            scale,
            new_zoom,
            event.position,
            cx,
        );
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(window, cx);
        } else if self.crop.is_some() {
            self.cancel_crop(window, cx);
        } else if self.banner_visible {
            self.banner_visible = false;
            cx.notify();
        }
    }

    fn toolbar(&self, entity: &Entity<ProtoApp>) -> impl IntoElement {
        let buttons = Cmd::ALL
            .iter()
            .map(|&cmd| self.command_button(cmd, entity).into_any_element())
            .collect::<Vec<_>>();
        div()
            .w_full()
            .bg(rgb(PANEL))
            .px(px(6.))
            .py(px(4.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(buttons)
    }

    fn top_bar(&self, entity: &Entity<ProtoApp>) -> AnyElement {
        if self.crop.is_some() {
            self.crop_bar(entity)
        } else {
            self.toolbar(entity).into_any_element()
        }
    }

    fn crop_bar(&self, entity: &Entity<ProtoApp>) -> AnyElement {
        let font_size = self.font_size;
        let cancel_entity = Entity::clone(entity);
        let apply_entity = Entity::clone(entity);
        div()
            .w_full()
            .bg(rgb(PANEL))
            .px(px(8.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.crop_field("X", self.input_x.clone(), CropField::X, entity))
            .child(self.crop_field("Y", self.input_y.clone(), CropField::Y, entity))
            .child(self.crop_field("W", self.input_w.clone(), CropField::W, entity))
            .child(self.crop_field("H", self.input_h.clone(), CropField::H, entity))
            .child(div().flex_1())
            .child(
                Button::new("crop-cancel")
                    .text_size(px(font_size as f32))
                    .px(px(10.))
                    .py(px(3.))
                    .bg(rgb(CARD))
                    .text_color(rgb(TEXT))
                    .hover(|style| style.bg(rgb(CARD_HOVER)))
                    .rounded(px(3.))
                    .on_click(move |_, window, cx| {
                        cancel_entity.update(cx, |this, cx| this.cancel_crop(window, cx));
                    })
                    .child("取消"),
            )
            .child(
                Button::new("crop-apply")
                    .text_size(px(font_size as f32))
                    .px(px(10.))
                    .py(px(3.))
                    .bg(rgb(ACCENT))
                    .text_color(rgb(BG))
                    .rounded(px(3.))
                    .on_click(move |_, window, cx| {
                        apply_entity.update(cx, |this, cx| this.apply_crop(window, cx));
                    })
                    .child("套用"),
            )
            .into_any_element()
    }

    fn crop_field(
        &self,
        label: &'static str,
        input: Entity<InputState>,
        field: CropField,
        entity: &Entity<ProtoApp>,
    ) -> AnyElement {
        let drag_entity = Entity::clone(entity);
        div()
            .flex()
            .items_center()
            .h(px(24.))
            .border_1()
            .border_color(rgb(CARD))
            .rounded(px(3.))
            .bg(rgb(CARD))
            .overflow_hidden()
            .child(
                div()
                    .id(("crop-field-label", field as usize))
                    .w(px(20.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(0x2c2c2c))
                    .text_color(rgb(MUTED))
                    .child(label)
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        drag_entity.update(cx, |this, cx| {
                            this.begin_field_drag(field, event, window, cx)
                        });
                    }),
            )
            .child(
                div()
                    .w(px(64.))
                    .h_full()
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .child(Input::new(&input)),
            )
            .into_any_element()
    }

    fn command_button(&self, cmd: Cmd, entity: &Entity<ProtoApp>) -> Button {
        let enabled = self.command_enabled(cmd);
        let entity = entity.clone();
        Button::new(("toolbar-command", cmd as usize))
            .disabled(!enabled)
            .h(px(24.))
            .min_w(px(34.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .bg(rgb(CARD))
            .hover(|style| style.bg(rgb(CARD_HOVER)))
            .text_color(rgb(TEXT))
            .text_size(px(self.font_size as f32))
            .styles(|styles| styles.disabled(|style| style.opacity(0.45)))
            .on_click(move |_event, window, cx| {
                entity.update(cx, |this, cx| this.run_command(cmd, window, cx));
            })
            .child(cmd.label(self.presentation))
    }

    fn list_panel(&self, entity: &Entity<ProtoApp>) -> AnyElement {
        let count_label = format!("{} 張", self.entries.len());
        let row_height = self.row_height();
        let density = self.density.thumbnail_px();
        let font_size = self.font_size;
        let sizes = Rc::new(vec![
            size(px(RAIL_WIDTH), px(row_height));
            self.entries.len()
        ]);
        let list_view = Entity::clone(entity);
        let row_source_entity = Entity::clone(entity);
        let list = v_virtual_list(list_view, "directory-list", sizes, move |this, range, _window, _cx| {
            range
                .map(|ix| {
                    let entry = &this.entries[ix];
                    let selected = this.selected == ix;
                    let thumb = entry.thumbnail.clone();
                    let tw = entry.thumb_w;
                    let th = entry.thumb_h;
                    let name = entry.name.clone();
                    let row_entity = row_source_entity.clone();
                    let row_padding = 4.0;
                    let thumb_side = density;
                    let row = div()
                        .id(("directory-row", ix))
                        .w_full()
                        .h(px(row_height))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(row_padding))
                        .rounded(px(4.))
                        .bg(if selected {
                            rgb(0x1d3a5c)
                        } else {
                            rgb(CARD)
                        })
                        .when(selected, |this| this.border_1().border_color(rgb(ACCENT)))
                        .hover(|style| style.bg(rgb(CARD_HOVER)))
                        .cursor_pointer()
                        .on_click(move |_event, window, cx| {
                            row_entity.update(cx, |this, cx| this.select_index(ix, window, cx));
                        })
                        .child(
                            div()
                                .w(px(thumb_side))
                                .h(px(thumb_side))
                                .flex_none()
                                .rounded(px(2.))
                                .overflow_hidden()
                                .bg(rgb(CHECK_A))
                                .child(
                                    canvas(
                                        |_, _, _| {},
                                        move |bounds, _, window, _| {
                                            if tw == 0 || th == 0 {
                                                return;
                                            }
                                            let box_w = bounds.size.width.as_f32();
                                            let box_h = bounds.size.height.as_f32();
                                            let scale = (box_w / tw as f32).min(box_h / th as f32);
                                            let dw = tw as f32 * scale;
                                            let dh = th as f32 * scale;
                                            let dest = Bounds::new(
                                                point(
                                                    px(bounds.origin.x.as_f32() + (box_w - dw) / 2.0),
                                                    px(bounds.origin.y.as_f32() + (box_h - dh) / 2.0),
                                                ),
                                                size(px(dw), px(dh)),
                                            );
                                            let _ = window.paint_image(
                                                dest,
                                                dest,
                                                Corners::default(),
                                                thumb.clone(),
                                                0,
                                                false,
                                            );
                                        },
                                    )
                                    .size_full(),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .text_size(px(font_size as f32))
                                        .text_color(rgb(TEXT))
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .truncate()
                                        .child(name),
                                ),
                        );
                    row.into_any_element()
                })
                .collect()
        })
        .track_scroll(&self.list_scroll)
        .size_full();

        let folder_entity = Entity::clone(entity);
        div()
            .w_full()
            .h_full()
            .bg(rgb(PANEL))
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_none()
                    .child(
                        div()
                            .text_size(px((font_size as f32 * 0.85).max(10.0)))
                            .text_color(rgb(MUTED))
                            .child(count_label),
                    )
                    .child(
                        div()
                            .id("open-folder-placeholder")
                            .text_size(px((font_size as f32 * 0.85).max(10.0)))
                            .text_color(rgb(ACCENT))
                            .child("開啟資料夾…")
                            .cursor_pointer()
                            .on_click(move |_event, _window, cx| {
                                folder_entity.update(cx, |this, cx| {
                                    this.status = Some("原型未接上：開啟資料夾".to_owned());
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .child(div().flex_1().min_h(px(0.)).w_full().child(list))
            .into_any_element()
    }

    fn status_bar(&self, window: &mut Window) -> impl IntoElement {
        let image = self.current_image();
        let left = match image {
            Some(entry) => format!("{}/{}  {}", self.selected + 1, self.entries.len(), entry.name),
            None => "沒有影像".to_owned(),
        };
        let right = match image {
            Some(entry) => {
                let bounds = self.canvas_bounds();
                let zoom = zoom_for(
                    self.zoom,
                    entry.width,
                    entry.height,
                    bounds,
                    window.scale_factor(),
                );
                format!(
                    "{} × {}  ·  {}  ·  {:.0}%",
                    entry.width,
                    entry.height,
                    entry.format,
                    zoom * 100.0
                )
            }
            None => String::new(),
        };
        let small = (self.font_size as f32 * 0.85).max(10.0);
        let mut left_row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().child(left));
        if let Some(status) = &self.status {
            left_row = left_row.child(
                div()
                    .text_color(rgb(WARN))
                    .child(status.clone()),
            );
        }
        div()
            .w_full()
            .h(px(STATUS_HEIGHT))
            .flex_none()
            .bg(rgb(PANEL))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .text_size(px(small))
            .text_color(rgb(MUTED))
            .child(left_row)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(right)
                    .child(div().text_color(rgb(WARN)).child("GPUI 原型")),
            )
    }

    fn banner(&self, entity: &Entity<ProtoApp>) -> impl IntoElement {
        let entity = entity.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .bg(rgb(ERROR_BG))
            .px(px(10.))
            .py(px(6.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_color(rgb(TEXT)).child("無法開啟"))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child("GPUI 原型示範：banner"),
                    ),
            )
            .child(
                div()
                    .id("banner-close")
                    .px(px(6.))
                    .text_color(rgb(TEXT))
                    .child("×")
                    .cursor_pointer()
                    .on_click(move |_event, _window, cx| {
                        entity.update(cx, |this, cx| {
                            this.banner_visible = false;
                            cx.notify();
                        });
                    }),
            )
    }

    fn canvas_view(&self, entity: &Entity<ProtoApp>) -> AnyElement {
        let paint_entity = Entity::clone(entity);
        let event_entity = Entity::clone(entity);
        let bounds_cell = self.canvas_bounds.clone();
        canvas(
            move |bounds, window, _cx| {
                let changed = {
                    let mut cell = bounds_cell.borrow_mut();
                    if *cell == bounds {
                        false
                    } else {
                        *cell = bounds;
                        true
                    }
                };
                if changed {
                    window.refresh();
                }
            },
            move |bounds, _state, window, cx| {
                paint_scene(&paint_entity, bounds, window, cx);
                register_canvas_events(&event_entity, bounds, window);
            },
        )
        .size_full()
        .into_any_element()
    }

    fn settings_dialog(&self, entity: &Entity<ProtoApp>, cx: &mut Context<Self>) -> AnyElement {
        let panel = self.settings_panel(entity);
        let cancel_entity = Entity::clone(entity);
        Dialog::new(cx)
            .open(self.settings_open)
            .focus_handle(self.modal_focus.clone())
            .accessibility_label("設定")
            .on_cancel(move |_, window, cx| {
                cancel_entity.update(cx, |this, cx| this.close_settings(window, cx));
                true
            })
            .on_ok(|_, _, _| false)
            .backdrop(div().size_full().bg(rgba(0x000000a0)))
            .popup(DialogPopup::new().child(panel))
            .into_any_element()
    }

    fn settings_panel(&self, entity: &Entity<ProtoApp>) -> AnyElement {
        let font_size = self.font_size;
        let small = (font_size as f32 * 0.85).max(10.0);
        let close_x_entity = Entity::clone(entity);
        let reset_entity = Entity::clone(entity);
        let close_entity = Entity::clone(entity);
        div()
            .w(px(560.))
            .h(px(430.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(CARD))
            .rounded(px(6.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(font_size as f32))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(16.)).child("設定"))
                    .child(
                        Button::new("settings-close-x")
                            .text_size(px(font_size as f32))
                            .w(px(24.))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(PANEL))
                            .text_color(rgb(TEXT))
                            .hover(|style| style.bg(rgb(CARD_HOVER)))
                            .on_click(move |_, window, cx| {
                                close_x_entity.update(cx, |this, cx| {
                                    this.close_settings(window, cx)
                                });
                            })
                            .child("×"),
                    ),
            )
            .child(div().text_size(px(small)).text_color(rgb(MUTED)).child("介面"))
            .child(self.settings_row_select(
                entity,
                "清單密度",
                self.density.label(),
                &[("s", "S"), ("m", "M"), ("l", "L")],
                SelectKind::Density,
                self.open_select == Some(SelectKind::Density),
                self.density_focus.clone(),
            ))
            .child(self.settings_row_select(
                entity,
                "按鈕呈現",
                self.presentation.label(),
                &[
                    ("short", "短標籤"),
                    ("short_full", "短＋完整"),
                    ("full", "只有完整"),
                ],
                SelectKind::Presentation,
                self.open_select == Some(SelectKind::Presentation),
                self.presentation_focus.clone(),
            ))
            .child(self.settings_row_select(
                entity,
                "字級",
                self.font_size_label(),
                &[("12", "12"), ("14", "14"), ("16", "16")],
                SelectKind::FontSize,
                self.open_select == Some(SelectKind::FontSize),
                self.font_focus.clone(),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().child("顯示清單"))
                    .child(self.checkbox(entity, "show-list", self.show_list, "顯示清單")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().child("顯示隱藏檔"))
                    .child(self.checkbox(entity, "show-hidden", self.show_hidden, "顯示隱藏檔")),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(4.))
                    .child(
                        Button::new("settings-reset")
                            .text_size(px(font_size as f32))
                            .px(px(8.))
                            .py(px(4.))
                            .bg(rgb(CARD))
                            .text_color(rgb(TEXT))
                            .hover(|style| style.bg(rgb(CARD_HOVER)))
                            .rounded(px(3.))
                            .on_click(move |_, _window, cx| {
                                reset_entity.update(cx, |this, cx| {
                                    this.density = Density::M;
                                    this.presentation = Presentation::Short;
                                    this.font_size = 14;
                                    this.show_list = true;
                                    this.show_hidden = false;
                                    this.open_select = None;
                                    this.list_scroll
                                        .scroll_to_item(this.selected, ScrollStrategy::Nearest);
                                    cx.notify();
                                });
                            })
                            .child("重設為預設"),
                    )
                    .child(
                        Button::new("settings-close")
                            .text_size(px(font_size as f32))
                            .px(px(8.))
                            .py(px(4.))
                            .bg(rgb(ACCENT))
                            .text_color(rgb(BG))
                            .rounded(px(3.))
                            .on_click(move |_, window, cx| {
                                close_entity.update(cx, |this, cx| {
                                    this.close_settings(window, cx)
                                });
                            })
                            .child("關閉"),
                    ),
            )
            .into_any_element()
    }

    fn font_size_label(&self) -> &'static str {
        match self.font_size {
            12 => "12",
            14 => "14",
            16 => "16",
            _ => "14",
        }
    }

    fn checkbox(
        &self,
        entity: &Entity<ProtoApp>,
        id: &'static str,
        checked: bool,
        label: &'static str,
    ) -> AnyElement {
        let entity = Entity::clone(entity);
        Checkbox::new(id)
            .checked(checked)
            .accessibility_label(label)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .on_change(move |state, _event, _window, cx| {
                let value = state == CheckboxState::Checked;
                entity.update(cx, |this, cx| {
                    if id == "show-hidden" {
                        this.show_hidden = value;
                    } else {
                        this.show_list = value;
                        if value {
                            this.list_scroll
                                .scroll_to_item(this.selected, ScrollStrategy::Nearest);
                        }
                    }
                    cx.notify();
                });
            })
            .child(
                CheckboxIndicator::new()
                    .checked(checked)
                    .w(px(16.))
                    .h(px(16.))
                    .border_1()
                    .border_color(rgb(ACCENT))
                    .rounded(px(2.))
                    .bg(rgb(CARD))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(8.))
                            .h(px(8.))
                            .bg(rgb(if checked { ACCENT } else { CARD })),
                    ),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn settings_row_select(
        &self,
        entity: &Entity<ProtoApp>,
        label: &'static str,
        current_label: &'static str,
        options: &'static [(&'static str, &'static str)],
        kind: SelectKind,
        open: bool,
        focus: FocusHandle,
    ) -> AnyElement {
        let open_entity = Entity::clone(entity);
        let trigger_entity = Entity::clone(entity);
        let focus_for_trigger = focus.clone();
        let current_label = current_label.to_owned();
        let trigger_label = current_label.clone();
        let trigger = div()
            .id(("select-trigger", kind as usize))
            .w(px(190.))
            .h(px(26.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(CARD))
            .rounded(px(3.))
            .text_color(rgb(TEXT))
            .child(trigger_label)
            .child(div().text_color(rgb(MUTED)).child("▾"))
            .cursor_pointer()
            .on_click(move |_event, window, cx| {
                let next = if open { None } else { Some(kind) };
                focus_for_trigger.focus(window, cx);
                trigger_entity.update(cx, |this, cx| {
                    this.open_select = next;
                    cx.notify();
                });
            });

        let focus_for_menu = focus.clone();
        let menu = options
            .iter()
            .enumerate()
            .map(|(index, &(value, text))| {
                let entity = Entity::clone(entity);
                let focus = focus_for_menu.clone();
                let selected = text == current_label;
                div()
                    .id(("select-option", kind as usize * 32 + index))
                    .w_full()
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .bg(if selected { rgb(0x2f3b4a) } else { rgb(BG) })
                    .hover(|style| style.bg(rgb(CARD_HOVER)))
                    .text_color(rgb(if selected { ACCENT } else { TEXT }))
                    .child(text)
                    .cursor_pointer()
                    .on_click(move |_event, window, cx| {
                        focus.focus(window, cx);
                        entity.update(cx, |this, cx| {
                            this.apply_select(kind, value);
                            this.open_select = None;
                            cx.notify();
                        });
                    })
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let select = Select::new(("setting-select", kind as usize))
            .open(open)
            .accessibility_label(label)
            .accessibility_value(current_label)
            .focus_handle(&focus)
            .on_open_change(move |open, _window, cx| {
                open_entity.update(cx, |this, cx| {
                    this.open_select = if open { Some(kind) } else { None };
                    cx.notify();
                });
            })
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(trigger);
        let select = if open {
            select.child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(190.))
                    .border_1()
                    .border_color(rgb(ACCENT))
                    .rounded(px(3.))
                    .overflow_hidden()
                    .children(menu),
            )
        } else {
            select
        };

        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.))
            .child(div().pt(px(3.)).child(label))
            .child(select)
            .into_any_element()
    }

    fn apply_select(&mut self, kind: SelectKind, value: &'static str) {
        match kind {
            SelectKind::Density => {
                self.density = match value {
                    "s" => Density::S,
                    "l" => Density::L,
                    _ => Density::M,
                };
            }
            SelectKind::Presentation => {
                self.presentation = match value {
                    "short_full" => Presentation::ShortFull,
                    "full" => Presentation::Full,
                    _ => Presentation::Short,
                };
            }
            SelectKind::FontSize => {
                self.font_size = match value {
                    "12" => 12,
                    "16" => 16,
                    _ => 14,
                };
            }
        }
    }
}

impl Density {
    fn label(self) -> &'static str {
        match self {
            Density::S => "S",
            Density::M => "M",
            Density::L => "L",
        }
    }
}

impl Render for ProtoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        RENDER_COUNT.fetch_add(1, Ordering::Relaxed);
        let entity = cx.entity();
        let key_context = if self.settings_open {
            "Proto Modal"
        } else if self.crop.is_some() {
            "Proto Crop"
        } else {
            "Proto"
        };
        let middle = div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .when(self.show_list(), |this| {
                this.child(
                    div()
                        .w(px(RAIL_WIDTH))
                        .h_full()
                        .flex_none()
                        .overflow_hidden()
                        .child(self.list_panel(&entity)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .relative()
                    .overflow_hidden()
                    .bg(rgb(BG))
                    .child(self.canvas_view(&entity))
                    .when(self.banner_visible, |this| this.child(self.banner(&entity))),
            );
        div()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Noto Sans TC")
            .text_size(px(self.font_size as f32))
            .key_context(key_context)
            .track_focus(&self.root_focus)
            .on_action(cx.listener(|this, _: &FitImage, window, cx| {
                this.run_command(Cmd::Fit, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ActualSize, window, cx| {
                this.run_command(Cmd::Actual, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.run_command(Cmd::ZoomIn, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.run_command(Cmd::ZoomOut, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PrevImage, window, cx| {
                this.run_command(Cmd::Prev, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextImage, window, cx| {
                this.run_command(Cmd::Next, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleList, window, cx| {
                this.run_command(Cmd::ToggleList, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleFullscreen, window, cx| {
                this.run_command(Cmd::Fullscreen, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleBanner, _window, cx| {
                this.banner_visible = !this.banner_visible;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EscapeCurrent, window, cx| {
                this.escape(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSettings, window, cx| {
                if this.settings_open {
                    this.close_settings(window, cx);
                } else {
                    this.open_settings(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleCrop, window, cx| {
                if this.crop.is_some() {
                    this.cancel_crop(window, cx);
                } else {
                    this.run_command(Cmd::Crop, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ApplyCropSelection, window, cx| {
                if this.crop.is_some() {
                    this.apply_crop(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .child(self.top_bar(&entity))
            .child(middle)
            .child(self.status_bar(window))
            .child(self.settings_dialog(&entity, cx))
    }
}

fn paint_scene(
    entity: &Entity<ProtoApp>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let state = entity.read(cx);
    let Some(entry) = state.entries.get(state.selected) else {
        return;
    };
    if entry.width == 0 || entry.height == 0 {
        return;
    }
    let scale = window.scale_factor();
    let image_rect = image_rect_for(
        entry.width,
        entry.height,
        state.zoom,
        state.pan,
        bounds,
        scale,
    );
    if entry.has_alpha {
        paint_checker(bounds, image_rect, window);
    }
    for tile in &entry.tiles {
        let tile_w = tile.w as f32;
        let tile_h = tile.h as f32;
        let dest = Bounds::new(
            point(
                px(image_rect.origin.x.as_f32()
                    + image_rect.size.width.as_f32() * tile.x as f32 / entry.width as f32),
                px(image_rect.origin.y.as_f32()
                    + image_rect.size.height.as_f32() * tile.y as f32 / entry.height as f32),
            ),
            size(
                px(image_rect.size.width.as_f32() * tile_w / entry.width as f32),
                px(image_rect.size.height.as_f32() * tile_h / entry.height as f32),
            ),
        );
        if !bounds.intersects(&dest) {
            continue;
        }
        let _ = window.paint_image(bounds, dest, Corners::default(), tile.image.clone(), 0, false);
    }
    if let Some(crop) = state.crop {
        paint_crop_overlay(window, bounds, image_rect, entry.width, entry.height, crop);
    }
}

fn register_canvas_events(
    entity: &Entity<ProtoApp>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let handle = entity.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            handle.update(cx, |this, cx| {
                this.on_canvas_mouse_down(event, bounds, window, cx)
            });
        }
    });
    let handle = entity.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            handle.update(cx, |this, cx| {
                this.on_canvas_mouse_move(event, bounds, window, cx)
            });
        }
    });
    let handle = entity.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
        if phase == DispatchPhase::Bubble {
            let _ = event;
            handle.update(cx, |this, cx| this.on_canvas_mouse_up(cx));
        }
    });
    let handle = entity.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            handle.update(cx, |this, cx| {
                this.on_canvas_scroll(event, bounds, window, cx)
            });
        }
    });
}

fn paint_checker(bounds: Bounds<Pixels>, image_rect: Bounds<Pixels>, window: &mut Window) {
    let visible = bounds.intersect(&image_rect);
    if visible.size.width.as_f32() <= 0.0 || visible.size.height.as_f32() <= 0.0 {
        return;
    }
    let x0 = ((visible.origin.x.as_f32() - image_rect.origin.x.as_f32()) / CHECKER).floor() as i32;
    let x1 = ((visible.origin.x.as_f32() + visible.size.width.as_f32() - image_rect.origin.x.as_f32()) / CHECKER).ceil()
        as i32;
    let y0 = ((visible.origin.y.as_f32() - image_rect.origin.y.as_f32()) / CHECKER).floor() as i32;
    let y1 = ((visible.origin.y.as_f32() + visible.size.height.as_f32() - image_rect.origin.y.as_f32()) / CHECKER).ceil()
        as i32;
    for gy in y0..y1 {
        for gx in x0..x1 {
            let cell = Bounds::new(
                point(
                    px(image_rect.origin.x.as_f32() + gx as f32 * CHECKER),
                    px(image_rect.origin.y.as_f32() + gy as f32 * CHECKER),
                ),
                size(px(CHECKER), px(CHECKER)),
            );
            let clipped = cell.intersect(&visible);
            if clipped.size.width.as_f32() <= 0.0 || clipped.size.height.as_f32() <= 0.0 {
                continue;
            }
            let color = if (gx + gy) % 2 == 0 { CHECK_A } else { CHECK_B };
            window.paint_quad(fill(clipped, rgb(color)));
        }
    }
}

fn parse_crop_number(input: &Entity<InputState>, cx: &App) -> Option<u32> {
    input
        .read(cx)
        .value()
        .trim()
        .parse::<u32>()
        .ok()
}

fn initial_crop(width: u32, height: u32) -> CropRect {
    let w = ((width as f32 * 0.6).round() as u32).clamp(1, width.max(1));
    let h = ((height as f32 * 0.6).round() as u32).clamp(1, height.max(1));
    CropRect {
        x: ((width - w) / 2) as f32,
        y: ((height - h) / 2) as f32,
        w: w as f32,
        h: h as f32,
    }
}

fn crop_from_points(a: (f32, f32), b: (f32, f32), width: u32, height: u32) -> CropRect {
    let max_x = width.saturating_sub(1) as f32;
    let max_y = height.saturating_sub(1) as f32;
    let x = a.0.min(b.0).clamp(0.0, max_x).round();
    let y = a.1.min(b.1).clamp(0.0, max_y).round();
    let right = a.0.max(b.0).clamp(0.0, width as f32);
    let bottom = a.1.max(b.1).clamp(0.0, height as f32);
    let max_w = (width as f32 - x).max(1.0);
    let max_h = (height as f32 - y).max(1.0);
    CropRect {
        x,
        y,
        w: (right - x).max(1.0).min(max_w).round(),
        h: (bottom - y).max(1.0).min(max_h).round(),
    }
}

fn resize_crop(
    start: CropRect,
    handle: Handle,
    point: (f32, f32),
    width: u32,
    height: u32,
) -> CropRect {
    let (px, py) = point;
    let mut left = start.x;
    let mut top = start.y;
    let mut right = start.x + start.w;
    let mut bottom = start.y + start.h;
    match handle {
        Handle::Nw => {
            left = px.min(right - 1.0);
            top = py.min(bottom - 1.0);
        }
        Handle::N => {
            top = py.min(bottom - 1.0);
        }
        Handle::Ne => {
            right = px.max(left + 1.0);
            top = py.min(bottom - 1.0);
        }
        Handle::E => {
            right = px.max(left + 1.0);
        }
        Handle::Se => {
            right = px.max(left + 1.0);
            bottom = py.max(top + 1.0);
        }
        Handle::S => {
            bottom = py.max(top + 1.0);
        }
        Handle::Sw => {
            left = px.min(right - 1.0);
            bottom = py.max(top + 1.0);
        }
        Handle::W => {
            left = px.min(right - 1.0);
        }
    }
    let left = left.clamp(0.0, width as f32);
    let top = top.clamp(0.0, height as f32);
    let right = right.clamp(0.0, width as f32);
    let bottom = bottom.clamp(0.0, height as f32);
    let x = left.round().min(width.saturating_sub(1) as f32);
    let y = top.round().min(height.saturating_sub(1) as f32);
    CropRect {
        x,
        y,
        w: (right - left).max(1.0).round().min(width as f32 - x),
        h: (bottom - top).max(1.0).round().min(height as f32 - y),
    }
}

fn screen_to_image(
    position: Point<Pixels>,
    image_rect: Bounds<Pixels>,
    width: u32,
    height: u32,
) -> (f32, f32) {
    let rect_w = image_rect.size.width.as_f32().max(1.0);
    let rect_h = image_rect.size.height.as_f32().max(1.0);
    let x = (position.x.as_f32() - image_rect.origin.x.as_f32()) / rect_w * width as f32;
    let y = (position.y.as_f32() - image_rect.origin.y.as_f32()) / rect_h * height as f32;
    (x.clamp(0.0, width as f32), y.clamp(0.0, height as f32))
}

fn crop_screen_rect(
    crop: CropRect,
    image_rect: Bounds<Pixels>,
    width: u32,
    height: u32,
) -> Bounds<Pixels> {
    let sx = image_rect.size.width.as_f32() / width.max(1) as f32;
    let sy = image_rect.size.height.as_f32() / height.max(1) as f32;
    Bounds::new(
        point(
            px(image_rect.origin.x.as_f32() + crop.x * sx),
            px(image_rect.origin.y.as_f32() + crop.y * sy),
        ),
        size(px(crop.w * sx), px(crop.h * sy)),
    )
}

fn handle_centers(selection: Bounds<Pixels>) -> [(Handle, Point<Pixels>); 8] {
    let x0 = selection.origin.x.as_f32();
    let y0 = selection.origin.y.as_f32();
    let x1 = x0 + selection.size.width.as_f32();
    let y1 = y0 + selection.size.height.as_f32();
    let cx = (x0 + x1) / 2.0;
    let cy = (y0 + y1) / 2.0;
    [
        (Handle::Nw, point(px(x0), px(y0))),
        (Handle::N, point(px(cx), px(y0))),
        (Handle::Ne, point(px(x1), px(y0))),
        (Handle::E, point(px(x1), px(cy))),
        (Handle::Se, point(px(x1), px(y1))),
        (Handle::S, point(px(cx), px(y1))),
        (Handle::Sw, point(px(x0), px(y1))),
        (Handle::W, point(px(x0), px(cy))),
    ]
}

fn handle_at(selection: Bounds<Pixels>, position: Point<Pixels>) -> Option<Handle> {
    const RADIUS: f32 = 8.0;
    handle_centers(selection).into_iter().find_map(|(handle, center)| {
        let dx = (position.x.as_f32() - center.x.as_f32()).abs();
        let dy = (position.y.as_f32() - center.y.as_f32()).abs();
        (dx <= RADIUS && dy <= RADIUS).then_some(handle)
    })
}

fn paint_crop_overlay(
    window: &mut Window,
    clip: Bounds<Pixels>,
    image_rect: Bounds<Pixels>,
    width: u32,
    height: u32,
    crop: CropRect,
) {
    let selection = crop_screen_rect(crop, image_rect, width, height);
    let dim = rgba(0x000000a0);
    let left = image_rect.origin.x.as_f32();
    let right = left + image_rect.size.width.as_f32();
    let top = image_rect.origin.y.as_f32();
    let bottom = top + image_rect.size.height.as_f32();
    let sx0 = selection.origin.x.as_f32();
    let sy0 = selection.origin.y.as_f32();
    let sx1 = sx0 + selection.size.width.as_f32();
    let sy1 = sy0 + selection.size.height.as_f32();

    paint_clipped_quad(
        window,
        clip,
        Bounds::new(
            point(px(left), px(top)),
            size(px((right - left).max(0.0)), px((sy0 - top).max(0.0))),
        ),
        dim,
    );
    paint_clipped_quad(
        window,
        clip,
        Bounds::new(
            point(px(left), px(sy1)),
            size(px((right - left).max(0.0)), px((bottom - sy1).max(0.0))),
        ),
        dim,
    );
    paint_clipped_quad(
        window,
        clip,
        Bounds::new(
            point(px(left), px(sy0)),
            size(px((sx0 - left).max(0.0)), px((sy1 - sy0).max(0.0))),
        ),
        dim,
    );
    paint_clipped_quad(
        window,
        clip,
        Bounds::new(
            point(px(sx1), px(sy0)),
            size(px((right - sx1).max(0.0)), px((sy1 - sy0).max(0.0))),
        ),
        dim,
    );
    window.paint_quad(outline(selection, rgb(ACCENT), BorderStyle::Solid));
    for (_, center) in handle_centers(selection) {
        let handle = Bounds::new(
            point(px(center.x.as_f32() - 4.0), px(center.y.as_f32() - 4.0)),
            size(px(8.), px(8.)),
        );
        paint_clipped_quad(window, clip, handle, rgb(TEXT));
    }
}

fn paint_clipped_quad(
    window: &mut Window,
    clip: Bounds<Pixels>,
    rect: Bounds<Pixels>,
    color: Rgba,
) {
    let clipped = rect.intersect(&clip);
    if clipped.size.width.as_f32() <= 0.0 || clipped.size.height.as_f32() <= 0.0 {
        return;
    }
    window.paint_quad(fill(clipped, color));
}

fn fit_zoom(width: u32, height: u32, bounds: Bounds<Pixels>, scale: f32) -> f32 {
    if width == 0 || height == 0 || bounds.size.width.as_f32() <= 1.0 || bounds.size.height.as_f32() <= 1.0 {
        return 1.0;
    }
    if width == 1 && height == 1 {
        return 1.0;
    }
    let vw = bounds.size.width.as_f32() * scale;
    let vh = bounds.size.height.as_f32() * scale;
    (vw / width as f32)
        .min(vh / height as f32)
        .clamp(MIN_ZOOM, MAX_ZOOM)
}

fn zoom_for(zoom: Zoom, width: u32, height: u32, bounds: Bounds<Pixels>, scale: f32) -> f32 {
    match zoom {
        Zoom::Fit => fit_zoom(width, height, bounds, scale),
        Zoom::Custom(value) => value.clamp(MIN_ZOOM, MAX_ZOOM),
    }
}

fn image_rect_for(
    width: u32,
    height: u32,
    zoom: Zoom,
    pan: Point<Pixels>,
    bounds: Bounds<Pixels>,
    scale: f32,
) -> Bounds<Pixels> {
    let zoom = zoom_for(zoom, width, height, bounds, scale);
    let w = width as f32 * zoom / scale.max(0.001);
    let h = height as f32 * zoom / scale.max(0.001);
    let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0 + pan.x.as_f32();
    let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0 + pan.y.as_f32();
    Bounds::new(point(px(cx - w / 2.0), px(cy - h / 2.0)), size(px(w), px(h)))
}

fn clamp_pan(
    pan: &mut Point<Pixels>,
    width: u32,
    height: u32,
    bounds: Bounds<Pixels>,
    scale: f32,
    zoom: f32,
) {
    let w = width as f32 * zoom / scale.max(0.001);
    let h = height as f32 * zoom / scale.max(0.001);
    let bw = bounds.size.width.as_f32();
    let bh = bounds.size.height.as_f32();
    if w <= bw {
        pan.x = px(0.);
    } else {
        let margin = (w + bw) * 0.5 - bw * 0.2;
        pan.x = px(pan.x.as_f32().clamp(-margin, margin));
    }
    if h <= bh {
        pan.y = px(0.);
    } else {
        let margin = (h + bh) * 0.5 - bh * 0.2;
        pan.y = px(pan.y.as_f32().clamp(-margin, margin));
    }
}
