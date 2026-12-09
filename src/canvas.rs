use crate::{theme, App, CropRatio, NormRect};
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

pub(crate) const MIN_ZOOM: f32 = 0.05;
pub(crate) const MAX_ZOOM: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Handle {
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

#[derive(Clone, Copy, Debug)]
pub(crate) struct CropDrag {
    pub(crate) handle: Handle,
    pub(crate) start_rect: Rect,
    pub(crate) start_pos: Pos2,
}

impl App {
    pub(crate) fn canvas(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        self.ppp = ctx.pixels_per_point();
        if self.loaded.is_none() {
            self.empty_state(ctx, ui);
            return;
        }

        let resp = ui.allocate_response(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        self.canvas_rect = rect;

        let Some((dw, dh)) = self.disp_px() else {
            return;
        };
        let ppp = self.ppp;
        let base = self.base_pts(dw, dh);
        if self.fit_mode {
            self.zoom =
                ((rect.width() / base.x).min(rect.height() / base.y)).clamp(MIN_ZOOM, MAX_ZOOM);
        }
        let size = base * self.zoom;
        self.clamp_pan(size, rect);
        let img_rect = Rect::from_center_size(rect.center() + self.pan, size);

        let painter = ui.painter_at(rect);
        paint_checker(&painter, rect, img_rect);
        self.paint_image(&painter, img_rect);
        self.paint_progress(&painter, rect);

        if self.crop_mode {
            self.crop_interaction(&resp, img_rect);
            self.paint_crop(&painter, rect, img_rect);
        } else {
            self.pan_zoom_input(ctx, &resp, rect);
        }
    }

    fn paint_image(&self, painter: &egui::Painter, img_rect: Rect) {
        let Some(l) = &self.loaded else { return };
        let crop = self.edits.crop.unwrap_or(NormRect::FULL);
        let tex = if self.zoom >= 1.0 {
            &l.nearest
        } else {
            &l.linear
        };
        painter.add(egui::Shape::mesh(image_mesh(
            tex,
            img_rect,
            crop,
            self.edits.rotation,
        )));
    }

    fn paint_progress(&self, painter: &egui::Painter, rect: Rect) {
        if self.loading_until <= self.now || self.loading_until <= 0.0 {
            return;
        }
        let total = (self.loading_until - self.load_started).max(0.001);
        let t = ((self.now - self.load_started) / total).clamp(0.0, 1.0);
        painter.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(rect.width() * t as f32, 2.0)),
            0.0,
            theme::ACCENT,
        );
        if self.now - self.load_started > 0.2 {
            painter.text(
                rect.min + Vec2::new(10.0, 8.0),
                egui::Align2::LEFT_TOP,
                "解碼中…",
                egui::FontId::proportional(12.0),
                theme::MUTED,
            );
        }
    }

    fn clamp_pan(&mut self, size: Vec2, canvas: Rect) {
        let mut p = self.pan;
        if size.x <= canvas.width() {
            p.x = 0.0;
        } else {
            let m = (size.x + canvas.width()) * 0.5 - canvas.width() * 0.2;
            p.x = p.x.clamp(-m, m);
        }
        if size.y <= canvas.height() {
            p.y = 0.0;
        } else {
            let m = (size.y + canvas.height()) * 0.5 - canvas.height() * 0.2;
            p.y = p.y.clamp(-m, m);
        }
        self.pan = p;
    }

    fn pan_zoom_input(&mut self, ctx: &egui::Context, resp: &egui::Response, rect: Rect) {
        if resp.hovered() {
            let (scroll, pinch, mods) =
                ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.modifiers));
            if scroll != 0.0 && !mods.command {
                let factor = 1.1f32.powf(scroll / 40.0);
                if let Some(pos) = resp.hover_pos() {
                    self.zoom_at(factor, pos, rect);
                }
            }
            if (pinch - 1.0).abs() > 1e-4 {
                let pos = resp.hover_pos().unwrap_or(rect.center());
                self.zoom_at(pinch, pos, rect);
            }
        }
        if resp.double_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if self.fit_mode {
                    let factor = 1.0 / self.zoom.max(1e-6);
                    self.zoom_at(factor, pos, rect);
                } else {
                    self.fit_mode = true;
                }
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary)
            || resp.dragged_by(egui::PointerButton::Middle)
        {
            self.pan += resp.drag_delta();
        }
        if resp.hovered() {
            ctx.set_cursor_icon(if resp.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
    }

    fn base_pts(&self, dw: u32, dh: u32) -> Vec2 {
        Vec2::new(dw as f32 / self.ppp, dh as f32 / self.ppp)
    }

    pub(crate) fn zoom_at(&mut self, factor: f32, pos: Pos2, canvas: Rect) {
        let Some((dw, dh)) = self.disp_px() else {
            return;
        };
        let base = Vec2::new(dw as f32 / self.ppp, dh as f32 / self.ppp);
        let old_size = base * self.zoom;
        let old_rect = Rect::from_center_size(canvas.center() + self.pan, old_size);
        let anchor = Vec2::new(
            ((pos.x - old_rect.min.x) / old_size.x).clamp(0.0, 1.0),
            ((pos.y - old_rect.min.y) / old_size.y).clamp(0.0, 1.0),
        );
        let new_zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom = new_zoom;
        self.fit_mode = false;
        let new_size = base * new_zoom;
        let new_min = pos - Vec2::new(anchor.x * new_size.x, anchor.y * new_size.y);
        self.pan = (new_min + new_size * 0.5) - canvas.center();
    }

    // ------------------------------------------------------------ crop

    fn crop_interaction(&mut self, resp: &egui::Response, img_rect: Rect) {
        let draft = self.crop_draft.map(|n| screen_rect(img_rect, n));
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let handle = match draft {
                    Some(d) => hit_handle(d, p).unwrap_or(if d.contains(p) {
                        Handle::Move
                    } else {
                        Handle::New
                    }),
                    None => Handle::New,
                };
                self.crop_drag = Some(CropDrag {
                    handle,
                    start_rect: draft.unwrap_or(Rect::from_min_size(p, Vec2::ZERO)),
                    start_pos: p,
                });
            }
        }
        if let Some(drag) = self.crop_drag {
            if resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let ratio = self.crop_ratio_screen();
                    if drag.handle == Handle::New {
                        let mut r = Rect::from_two_pos(drag.start_pos, p);
                        if let Some(ar) = ratio {
                            r = force_ratio(r, ar, drag.start_pos);
                        }
                        let min = egui::pos2(
                            r.min.x.clamp(img_rect.min.x, img_rect.max.x),
                            r.min.y.clamp(img_rect.min.y, img_rect.max.y),
                        );
                        let max = egui::pos2(
                            r.max.x.clamp(img_rect.min.x, img_rect.max.x),
                            r.max.y.clamp(img_rect.min.y, img_rect.max.y),
                        );
                        let r = Rect::from_min_max(min, max);
                        if r.width() >= 2.0 && r.height() >= 2.0 {
                            self.crop_draft = Some(norm_rect(r, img_rect));
                        }
                    } else {
                        let new = apply_handle(
                            drag.start_rect,
                            drag.handle,
                            p - drag.start_pos,
                            ratio,
                            img_rect,
                        );
                        self.crop_draft = Some(norm_rect(new, img_rect));
                    }
                }
            }
            if resp.drag_stopped() {
                // a stray click-drag should not leave a 2px selection behind
                if let Some(n) = self.crop_draft {
                    let size = Vec2::new(n.w() * img_rect.width(), n.h() * img_rect.height());
                    if size.x < 6.0 || size.y < 6.0 {
                        self.crop_draft = None;
                    }
                }
                self.crop_drag = None;
            }
        }
    }

    pub(crate) fn crop_ratio_screen(&self) -> Option<f32> {
        match self.crop_ratio {
            CropRatio::Free => None,
            CropRatio::Original => self.source_aspect(),
            r => r.ratio(),
        }
    }

    fn source_aspect(&self) -> Option<f32> {
        let l = self.loaded.as_ref()?;
        let (w, h) = if self.edits.rotation % 2 == 1 {
            (l.dims[1], l.dims[0])
        } else {
            (l.dims[0], l.dims[1])
        };
        Some(w as f32 / h.max(1) as f32)
    }

    pub(crate) fn reshape_crop_to_ratio(&mut self) {
        let Some(ratio) = self.crop_ratio_screen() else {
            return;
        };
        let Some((dw, dh)) = self.disp_px() else {
            return;
        };
        let target_norm = ratio * dh as f32 / dw.max(1) as f32;
        let Some(d) = self.crop_draft else { return };
        let (w, h) = (d.w().max(0.002), d.h().max(0.002));
        let (nw, nh) = if w / h > target_norm {
            let nw = (h * target_norm).min(1.0);
            (nw, h)
        } else {
            let nh = (w / target_norm).min(1.0);
            (w, nh)
        };
        let cx = (d.x0 + d.x1) * 0.5;
        let cy = (d.y0 + d.y1) * 0.5;
        let x0 = (cx - nw * 0.5).clamp(0.0, 1.0 - nw);
        let y0 = (cy - nh * 0.5).clamp(0.0, 1.0 - nh);
        self.crop_draft = Some(NormRect {
            x0,
            y0,
            x1: x0 + nw,
            y1: y0 + nh,
        });
    }

    fn paint_crop(&self, painter: &egui::Painter, canvas: Rect, img_rect: Rect) {
        let Some(norm) = self.crop_draft else {
            let font = egui::FontId::proportional(13.0);
            let galley = painter.layout_no_wrap(
                "拖曳以選取裁切範圍（Enter 套用、Esc 取消）".to_owned(),
                font,
                Color32::WHITE,
            );
            let pad = 6.0;
            let pos = img_rect.center() - galley.size() * 0.5;
            painter.rect_filled(
                Rect::from_min_size(
                    pos - Vec2::splat(pad),
                    galley.size() + Vec2::splat(pad * 2.0),
                ),
                4.0,
                Color32::from_black_alpha(200),
            );
            painter.galley(pos, galley, Color32::WHITE);
            return;
        };
        let r = screen_rect(img_rect, norm);
        let dim = Color32::from_black_alpha(150);
        let strips = [
            Rect::from_min_max(canvas.min, egui::pos2(canvas.max.x, r.min.y)),
            Rect::from_min_max(egui::pos2(canvas.min.x, r.max.y), canvas.max),
            Rect::from_min_max(
                egui::pos2(canvas.min.x, r.min.y),
                egui::pos2(r.min.x, r.max.y),
            ),
            Rect::from_min_max(
                egui::pos2(r.max.x, r.min.y),
                egui::pos2(canvas.max.x, r.max.y),
            ),
        ];
        for s in strips {
            if s.is_positive() {
                painter.rect_filled(s, 0.0, dim);
            }
        }
        painter.rect_stroke(r, 0.0, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
        // rule-of-thirds guides
        let guide = Stroke::new(1.0, Color32::from_white_alpha(50));
        for i in 1..3 {
            let t = i as f32 / 3.0;
            let x = r.min.x + r.width() * t;
            let y = r.min.y + r.height() * t;
            painter.line_segment([egui::pos2(x, r.min.y), egui::pos2(x, r.max.y)], guide);
            painter.line_segment([egui::pos2(r.min.x, y), egui::pos2(r.max.x, y)], guide);
        }
        for (_, p) in handle_points(r) {
            let hr = Rect::from_center_size(p, Vec2::splat(9.0));
            painter.rect_filled(hr, 1.0, Color32::WHITE);
            painter.rect_stroke(
                hr,
                1.0,
                Stroke::new(1.0, Color32::from_black_alpha(180)),
                StrokeKind::Inside,
            );
        }
        let (w, h) = self.disp_px().unwrap_or((1, 1));
        let label = format!(
            "{} × {}",
            (norm.w() * w as f32).round() as u32,
            (norm.h() * h as f32).round() as u32
        );
        let font = egui::FontId::proportional(12.0);
        let galley = painter.layout_no_wrap(label, font.clone(), Color32::WHITE);
        let pad = 4.0;
        let pos = egui::pos2(
            (r.min.x + 6.0).min(canvas.max.x - galley.size().x - pad * 2.0),
            (r.min.y + 6.0).min(canvas.max.y - galley.size().y - pad * 2.0),
        );
        painter.rect_filled(
            Rect::from_min_size(pos, galley.size() + Vec2::splat(pad * 2.0)),
            3.0,
            Color32::from_black_alpha(190),
        );
        painter.galley(pos + Vec2::splat(pad), galley, Color32::WHITE);
    }
}

// ---------------------------------------------------------------- helpers

pub(crate) fn zoom_by(app: &mut App, factor: f32) {
    let canvas = app.canvas_rect;
    if canvas.is_positive() {
        app.zoom_at(factor, canvas.center(), canvas);
    }
}

pub(crate) fn screen_rect(img: Rect, n: NormRect) -> Rect {
    Rect::from_min_max(
        egui::pos2(
            img.min.x + img.width() * n.x0,
            img.min.y + img.height() * n.y0,
        ),
        egui::pos2(
            img.min.x + img.width() * n.x1,
            img.min.y + img.height() * n.y1,
        ),
    )
}

pub(crate) fn norm_rect(r: Rect, img: Rect) -> NormRect {
    let w = img.width().max(1.0);
    let h = img.height().max(1.0);
    NormRect {
        x0: ((r.min.x - img.min.x) / w).clamp(0.0, 1.0),
        y0: ((r.min.y - img.min.y) / h).clamp(0.0, 1.0),
        x1: ((r.max.x - img.min.x) / w).clamp(0.0, 1.0),
        y1: ((r.max.y - img.min.y) / h).clamp(0.0, 1.0),
    }
}

pub(crate) fn handle_points(r: Rect) -> [(Handle, Pos2); 8] {
    let mid = r.center();
    [
        (Handle::TL, r.min),
        (Handle::T, egui::pos2(mid.x, r.min.y)),
        (Handle::TR, egui::pos2(r.max.x, r.min.y)),
        (Handle::R, egui::pos2(r.max.x, mid.y)),
        (Handle::BR, r.max),
        (Handle::B, egui::pos2(mid.x, r.max.y)),
        (Handle::BL, egui::pos2(r.min.x, r.max.y)),
        (Handle::L, egui::pos2(r.min.x, mid.y)),
    ]
}

fn hit_handle(r: Rect, p: Pos2) -> Option<Handle> {
    let mut best: Option<(Handle, f32)> = None;
    for (h, hp) in handle_points(r) {
        let d = hp.distance(p);
        if d < 12.0 && best.map_or(true, |(_, bd)| d < bd) {
            best = Some((h, d));
        }
    }
    best.map(|(h, _)| h)
}

fn clamp_inside(r: Rect, img: Rect) -> Rect {
    let mut t = r;
    if t.width() > img.width() {
        t = Rect::from_min_max(img.min, egui::pos2(img.max.x, t.max.y));
    }
    if t.height() > img.height() {
        t = Rect::from_min_max(egui::pos2(t.min.x, img.min.y), img.max);
    }
    let mut d = Vec2::ZERO;
    if t.min.x < img.min.x {
        d.x = img.min.x - t.min.x;
    } else if t.max.x > img.max.x {
        d.x = img.max.x - t.max.x;
    }
    if t.min.y < img.min.y {
        d.y = img.min.y - t.min.y;
    } else if t.max.y > img.max.y {
        d.y = img.max.y - t.max.y;
    }
    t.translate(d)
}

fn enforce_ratio(r: Rect, h: Handle, ar: f32, img: Rect) -> Rect {
    let (mut min, mut max) = (r.min, r.max);
    match h {
        Handle::TL => {
            let w = max.x - min.x;
            let nh = w / ar;
            min.y = max.y - nh;
            min.x = max.x - w;
        }
        Handle::TR => {
            let w = max.x - min.x;
            let nh = w / ar;
            min.y = max.y - nh;
        }
        Handle::BR => {
            let w = max.x - min.x;
            let nh = w / ar;
            max.y = min.y + nh;
        }
        Handle::BL => {
            let w = max.x - min.x;
            let nh = w / ar;
            min.y = max.y - nh;
        }
        Handle::T | Handle::B => {
            let hgt = max.y - min.y;
            let nw = hgt * ar;
            let cx = (min.x + max.x) * 0.5;
            min.x = cx - nw * 0.5;
            max.x = cx + nw * 0.5;
        }
        Handle::L | Handle::R => {
            let w = max.x - min.x;
            let nh = w / ar;
            let cy = (min.y + max.y) * 0.5;
            min.y = cy - nh * 0.5;
            max.y = cy + nh * 0.5;
        }
        Handle::Move | Handle::New => {}
    }
    let mut out = Rect::from_min_max(min, max);
    // keep the rect inside the image; shrink if the ratio pushed it out
    if out.min.x < img.min.x
        || out.max.x > img.max.x
        || out.min.y < img.min.y
        || out.max.y > img.max.y
    {
        out = clamp_inside(out, img);
        if out.width() > 2.0 && out.height() > 2.0 {
            out = Rect::from_min_max(
                out.min,
                egui::pos2(out.min.x + out.width(), out.min.y + out.height()),
            );
        }
    }
    out
}

fn force_ratio(r: Rect, ar: f32, anchor: Pos2) -> Rect {
    let w = r.width().max(1.0);
    let h = r.height().max(1.0);
    let (w2, h2) = if w / h > ar { (w, w / ar) } else { (h * ar, h) };
    let sx = if r.center().x >= anchor.x { 1.0 } else { -1.0 };
    let sy = if r.center().y >= anchor.y { 1.0 } else { -1.0 };
    Rect::from_two_pos(anchor, egui::pos2(anchor.x + sx * w2, anchor.y + sy * h2))
}

fn apply_handle(r: Rect, h: Handle, d: Vec2, ratio: Option<f32>, img: Rect) -> Rect {
    if h == Handle::Move {
        return clamp_inside(r.translate(d), img);
    }
    let mut min = r.min;
    let mut max = r.max;
    match h {
        Handle::L => min.x += d.x,
        Handle::R => max.x += d.x,
        Handle::T => min.y += d.y,
        Handle::B => max.y += d.y,
        Handle::TL => {
            min.x += d.x;
            min.y += d.y;
        }
        Handle::TR => {
            max.x += d.x;
            min.y += d.y;
        }
        Handle::BR => {
            max.x += d.x;
            max.y += d.y;
        }
        Handle::BL => {
            min.x += d.x;
            max.y += d.y;
        }
        Handle::Move | Handle::New => {}
    }
    let min_sz = 8.0;
    if max.x - min.x < min_sz {
        if matches!(h, Handle::L | Handle::TL | Handle::BL) {
            min.x = max.x - min_sz;
        } else {
            max.x = min.x + min_sz;
        }
    }
    if max.y - min.y < min_sz {
        if matches!(h, Handle::T | Handle::TL | Handle::TR) {
            min.y = max.y - min_sz;
        } else {
            max.y = min.y + min_sz;
        }
    }
    min.x = min.x.clamp(img.min.x, img.max.x - min_sz);
    max.x = max.x.clamp(img.min.x + min_sz, img.max.x);
    min.y = min.y.clamp(img.min.y, img.max.y - min_sz);
    max.y = max.y.clamp(img.min.y + min_sz, img.max.y);

    let mut rect = Rect::from_min_max(min, max);
    if let Some(ar) = ratio {
        rect = enforce_ratio(rect, h, ar, img);
    }
    rect
}

fn paint_checker(painter: &egui::Painter, canvas: Rect, img: Rect) {
    let vis = canvas.intersect(img);
    if !vis.is_positive() {
        return;
    }
    painter.rect_filled(vis, 0.0, theme::CHECK_A);
    let cell = 16.0;
    let start_x = img.min.x + ((vis.min.x - img.min.x) / cell).floor() * cell;
    let start_y = img.min.y + ((vis.min.y - img.min.y) / cell).floor() * cell;
    let mut drawn = 0;
    let mut y = start_y;
    while y < vis.max.y && drawn < 4000 {
        let row = ((y - img.min.y) / cell).round() as i32;
        let mut x = start_x;
        while x < vis.max.x && drawn < 4000 {
            let col = ((x - img.min.x) / cell).round() as i32;
            if (row + col) % 2 == 0 {
                let r = Rect::from_min_size(
                    egui::pos2(x.max(vis.min.x), y.max(vis.min.y)),
                    Vec2::splat(cell),
                )
                .intersect(vis);
                if r.is_positive() {
                    painter.rect_filled(r, 0.0, theme::CHECK_B);
                    drawn += 1;
                }
            }
            x += cell;
        }
        y += cell;
    }
}

fn image_mesh(tex: &egui::TextureHandle, screen: Rect, crop: NormRect, rotation: u8) -> egui::Mesh {
    let uv = |u: f32, v: f32| -> Pos2 {
        let (u, v) = match rotation % 4 {
            1 => (v, 1.0 - u),
            2 => (1.0 - u, 1.0 - v),
            3 => (1.0 - v, u),
            _ => (u, v),
        };
        egui::pos2(u, v)
    };
    let corners = [
        (screen.left_top(), (crop.x0, crop.y0)),
        (screen.right_top(), (crop.x1, crop.y0)),
        (screen.right_bottom(), (crop.x1, crop.y1)),
        (screen.left_bottom(), (crop.x0, crop.y1)),
    ];
    let mut mesh = egui::Mesh::with_texture(tex.id());
    for (pos, (u, v)) in corners {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            color: Color32::WHITE,
            uv: uv(u, v),
        });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh
}
