use crate::canvas;
use crate::theme;
use crate::{
    App, Cmd, CropRatio, Density, FontScale, ListStyle, NormRect, Presentation, Preset,
    ToolbarStyle,
};
use eframe::egui;
use egui::{Color32, Rect, Vec2};

fn truncate(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn ellipsize(painter: &egui::Painter, text: &str, font: egui::FontId, max_w: f32) -> String {
    let width = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    if width(text) <= max_w {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if width(&s) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>() + "…"
}

impl App {
    // ------------------------------------------------------------ toolbar

    pub(crate) fn cmd_button(&mut self, ui: &mut egui::Ui, cmd: Cmd) {
        let enabled = cmd.enabled(self);
        let text = match self.presentation {
            Presentation::Icon => cmd.short().to_owned(),
            Presentation::IconText => format!("{}  {}", cmd.short(), cmd.label()),
            Presentation::Text => cmd.label().to_owned(),
        };
        let mut button = egui::Button::new(text);
        if self.presentation == Presentation::Icon {
            button = button.min_size(egui::vec2(34.0, 24.0));
        }
        let resp = ui.add_enabled(enabled, button).on_hover_text(format!(
            "{}（{}）",
            cmd.label(),
            cmd.shortcut()
        ));
        if resp.clicked() {
            let ctx = ui.ctx().clone();
            self.exec(&ctx, cmd);
        }
    }

    pub(crate) fn toolbar_fixed(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for cmd in Cmd::ALL {
                self.cmd_button(ui, cmd);
            }
        });
    }

    pub(crate) fn toolbar_compact(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for cmd in [
                Cmd::Open,
                Cmd::Prev,
                Cmd::Next,
                Cmd::ZoomIn,
                Cmd::ZoomOut,
                Cmd::Fit,
                Cmd::Actual,
            ] {
                self.cmd_button(ui, cmd);
            }
            let mut chosen: Option<Cmd> = None;
            ui.menu_button("更多 ▾", |ui| {
                for cmd in [
                    Cmd::RotateCw,
                    Cmd::RotateCcw,
                    Cmd::Crop,
                    Cmd::Undo,
                    Cmd::SaveAs,
                    Cmd::Fullscreen,
                    Cmd::ToggleList,
                    Cmd::Help,
                    Cmd::Settings,
                ] {
                    let resp = ui.add_enabled(
                        cmd.enabled(self),
                        egui::Button::new(format!("{}  {}", cmd.label(), cmd.shortcut())),
                    );
                    if resp.clicked() {
                        chosen = Some(cmd);
                        ui.close();
                    }
                }
            });
            if let Some(c) = chosen {
                let ctx = ui.ctx().clone();
                self.exec(&ctx, c);
            }
        });
    }

    pub(crate) fn floating_toolbar(&mut self, ctx: &egui::Context) {
        type Group = (egui::Align2, Vec2, Vec<Cmd>);
        let groups: Vec<Group> = vec![
            (
                egui::Align2::LEFT_TOP,
                egui::vec2(10.0, 10.0),
                vec![Cmd::Open, Cmd::Prev, Cmd::Next, Cmd::ToggleList, Cmd::Help],
            ),
            (
                egui::Align2::RIGHT_TOP,
                egui::vec2(-10.0, 10.0),
                vec![
                    Cmd::ZoomIn,
                    Cmd::ZoomOut,
                    Cmd::Fit,
                    Cmd::Actual,
                    Cmd::RotateCw,
                    Cmd::RotateCcw,
                ],
            ),
            (
                egui::Align2::RIGHT_BOTTOM,
                egui::vec2(-10.0, -46.0),
                vec![
                    Cmd::Crop,
                    Cmd::Undo,
                    Cmd::SaveAs,
                    Cmd::Fullscreen,
                    Cmd::Settings,
                ],
            ),
        ];
        for (i, (align, off, cmds)) in groups.into_iter().enumerate() {
            egui::Area::new(egui::Id::unique(("float-toolbar", i)))
                .anchor(align, off)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style())
                        .fill(theme::PANEL)
                        .stroke(egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.55)))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for c in cmds {
                                    self.cmd_button(ui, c);
                                }
                            });
                        });
                });
        }
    }

    // ------------------------------------------------------------ crop bar

    pub(crate) fn crop_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.label(egui::RichText::new("裁切模式").strong())
                .on_hover_text("在畫面上拖曳選取範圍；拖曳把手調整大小；比例鎖影響選取與拖曳。");
            ui.separator();
            for r in CropRatio::ALL {
                if ui
                    .selectable_label(self.crop_ratio == r, r.label())
                    .clicked()
                {
                    self.crop_ratio = r;
                    self.reshape_crop_to_ratio();
                }
            }
            ui.separator();
            let (dw, dh) = self.disp_px().unwrap_or((1, 1));
            let (dwf, dhf) = (dw.max(1) as f32, dh.max(1) as f32);
            let draft = self.crop_draft;
            let has = draft.is_some();
            let d = draft.unwrap_or(NormRect {
                x0: 0.0,
                y0: 0.0,
                x1: 0.0,
                y1: 0.0,
            });
            let mut x = d.x0 * dwf;
            let mut y = d.y0 * dhf;
            let mut w = d.w() * dwf;
            let mut h = d.h() * dhf;
            let mut changed = false;
            changed |= ui
                .add_enabled(
                    has,
                    egui::DragValue::new(&mut x)
                        .speed(1.0)
                        .range(0.0..=dwf)
                        .prefix("X "),
                )
                .changed();
            changed |= ui
                .add_enabled(
                    has,
                    egui::DragValue::new(&mut y)
                        .speed(1.0)
                        .range(0.0..=dhf)
                        .prefix("Y "),
                )
                .changed();
            changed |= ui
                .add_enabled(
                    has,
                    egui::DragValue::new(&mut w)
                        .speed(1.0)
                        .range(0.0..=dwf)
                        .prefix("W "),
                )
                .changed();
            changed |= ui
                .add_enabled(
                    has,
                    egui::DragValue::new(&mut h)
                        .speed(1.0)
                        .range(0.0..=dhf)
                        .prefix("H "),
                )
                .changed();
            if changed && has {
                let x0 = (x / dwf).clamp(0.0, 1.0);
                let y0 = (y / dhf).clamp(0.0, 1.0);
                let x1 = ((x + w) / dwf).clamp(x0 + 0.001, 1.0);
                let y1 = ((y + h) / dhf).clamp(y0 + 0.001, 1.0);
                self.crop_draft = Some(NormRect { x0, y0, x1, y1 });
                if self.crop_ratio_screen().is_some() {
                    self.reshape_crop_to_ratio();
                }
            }
            ui.separator();
            if ui
                .add_enabled(has, egui::Button::new("套用（Enter）"))
                .clicked()
            {
                self.apply_crop();
            }
            if ui.button("取消（Esc）").clicked() {
                self.cancel_crop();
            }
        });
    }

    pub(crate) fn floating_crop_bar(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("float-cropbar"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 10.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::ACCENT))
                    .show(ui, |ui| self.crop_bar(ui));
            });
    }

    // ------------------------------------------------------------ lists

    fn list_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("目錄清單").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(format!("{} 張", self.entries.len())).weak());
            });
        });
        ui.separator();
    }

    pub(crate) fn rail(&mut self, ui: &mut egui::Ui) {
        self.list_header(ui);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = ui.available_width().max(60.0);
                self.list_items(ui, width);
            });
    }

    pub(crate) fn filmstrip(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let w = self.density.px() + 16.0;
                    self.list_items(ui, w);
                });
            });
    }

    pub(crate) fn drawer(&mut self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("drawer"))
            .anchor(egui::Align2::LEFT_CENTER, egui::vec2(8.0, 0.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.6)))
                    .show(ui, |ui| {
                        ui.set_width(430.0);
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("目錄清單（抽屜）").strong());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("關閉").clicked() {
                                        self.show_list = false;
                                    }
                                },
                            );
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height(520.0)
                            .show(ui, |ui| {
                                ui.add_enabled_ui(!self.crop_mode, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let w = self.density.px() + 30.0;
                                        self.list_items(ui, w);
                                    });
                                });
                            });
                    });
            });
    }

    fn list_items(&mut self, ui: &mut egui::Ui, width: f32) {
        for i in 0..self.entries.len() {
            if self.list_card(ui, i, width) {
                let ctx = ui.ctx().clone();
                self.select(&ctx, i);
            }
        }
    }

    fn list_card(&mut self, ui: &mut egui::Ui, i: usize, width: f32) -> bool {
        let thumb = self.density.px();
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(width, thumb + 20.0), egui::Sense::click());
        let selected = self.current == Some(i);
        let hovered = resp.hovered();
        let painter = ui.painter();

        let bg = if selected {
            theme::ACCENT.gamma_multiply(0.22)
        } else if hovered {
            theme::CARD_HOVER
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect.shrink(2.0), 4.0, bg);
        }

        let img_center = egui::pos2(rect.center().x, rect.min.y + thumb * 0.5 + 3.0);
        let box_rect = Rect::from_center_size(img_center, Vec2::splat(thumb));
        match &self.entries[i].thumb {
            Some(t) => {
                let dims = self.entries[i].dims.unwrap_or([1, 1]);
                let (tw, th) = (dims[0], dims[1]);
                let ar = tw as f32 / th.max(1) as f32;
                let (w, h) = if ar >= 1.0 {
                    (box_rect.width(), box_rect.width() / ar)
                } else {
                    (box_rect.height() * ar, box_rect.height())
                };
                let r = Rect::from_center_size(box_rect.center(), egui::vec2(w, h));
                painter.image(
                    t.id(),
                    r,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            None => {
                painter.rect_filled(box_rect, 3.0, theme::CARD_BG);
            }
        }

        let small = ui.style().text_styles[&egui::TextStyle::Small].size;
        let font = egui::FontId::proportional(small);
        let name = ellipsize(
            painter,
            &self.entries[i].name,
            font.clone(),
            rect.width() - 10.0,
        );
        painter.with_clip_rect(rect).text(
            egui::pos2(rect.center().x, rect.max.y - 16.0),
            egui::Align2::CENTER_TOP,
            name,
            font,
            if selected { theme::TEXT } else { theme::MUTED },
        );
        if selected {
            painter.rect_stroke(
                rect.shrink(2.0),
                4.0,
                egui::Stroke::new(1.5, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }

        resp.on_hover_text(&self.entries[i].name).clicked()
    }

    // ------------------------------------------------------------ status

    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter();
        let font = ui.style().text_styles[&egui::TextStyle::Small].clone();
        let cy = rect.center().y;
        let mut x = rect.min.x + 8.0;

        let idx = match self.current {
            Some(i) => format!("{}/{}", i + 1, self.entries.len()),
            None => format!("–/{}", self.entries.len()),
        };
        painter.text(
            egui::pos2(x, cy),
            egui::Align2::LEFT_CENTER,
            idx,
            font.clone(),
            theme::MUTED,
        );
        x += 44.0;

        let mut full_name = String::new();
        if let Some(l) = &self.loaded {
            full_name = l.name.clone();
            let (w, h) = self.disp_px().unwrap_or((l.dims[0], l.dims[1]));
            let right = format!("{}×{}   {:.0}%   {}", w, h, self.zoom * 100.0, l.format);
            let right_w = painter
                .layout_no_wrap(right.clone(), font.clone(), Color32::WHITE)
                .size()
                .x;
            painter.text(
                egui::pos2(rect.max.x - 8.0, cy),
                egui::Align2::RIGHT_CENTER,
                right,
                font.clone(),
                theme::MUTED,
            );
            let max_name_w = (rect.max.x - 16.0 - right_w - 12.0 - x).max(80.0);
            let name = ellipsize(painter, &l.name, font.clone(), max_name_w);
            painter.text(
                egui::pos2(x, cy),
                egui::Align2::LEFT_CENTER,
                name,
                font.clone(),
                theme::TEXT,
            );
            if self.edits.crop.is_some() {
                painter.text(
                    egui::pos2(x, cy + 0.0),
                    egui::Align2::LEFT_CENTER,
                    "",
                    font.clone(),
                    theme::ACCENT,
                );
                painter.text(
                    egui::pos2(rect.max.x - 8.0 - right_w - 10.0, cy),
                    egui::Align2::RIGHT_CENTER,
                    "已裁切",
                    font.clone(),
                    theme::ACCENT,
                );
            }
        }
        let resp = ui.interact(rect, ui.scope_id().with("statusbar"), egui::Sense::hover());
        if !full_name.is_empty() {
            resp.on_hover_text(full_name);
        }
    }

    // ------------------------------------------------------------ empty / error

    pub(crate) fn empty_state(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let h = ui.available_height();
        ui.add_space((h * 0.14).max(20.0));
        ui.vertical_centered(|ui| {
            ui.heading("影像檢視器");
            ui.add_space(10.0);
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("開啟檔案").size(18.0))
                        .min_size(egui::vec2(220.0, 44.0)),
                )
                .clicked()
            {
                self.exec(ctx, Cmd::Open);
            }
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(if std::env::var("WAYLAND_DISPLAY").is_ok() {
                    "或使用命令列參數"
                } else {
                    "或拖放檔案、或使用命令列參數"
                })
                .weak(),
            );
            if std::env::var("WAYLAND_DISPLAY").is_ok() {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(
                        "此環境（Wayland）不支援拖放：請用「開啟檔案」或命令列參數。",
                    )
                    .color(theme::WARN),
                );
            }
            ui.add_space(20.0);
            ui.label(egui::RichText::new("樣本").small().color(theme::MUTED));
            let names: Vec<(usize, String)> = self
                .entries
                .iter()
                .take(5)
                .enumerate()
                .map(|(i, e)| (i, truncate(&e.name, 44)))
                .collect();
            for (i, n) in names {
                if ui.link(n).clicked() {
                    self.select(ctx, i);
                }
            }
        });
    }

    pub(crate) fn error_banner(&mut self, ctx: &egui::Context) {
        let Some(msg) = self.error.clone() else {
            return;
        };
        egui::Area::new(egui::Id::unique("error-banner"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::ERROR_BG)
                    .stroke(egui::Stroke::new(1.0, theme::DANGER))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("無法開啟：{msg}")).color(theme::TEXT),
                            );
                            if ui.button("關閉").clicked() {
                                self.error = None;
                            }
                        });
                    });
            });
    }

    pub(crate) fn toast_area(&mut self, ctx: &egui::Context) {
        let Some((text, until)) = &self.toast else {
            return;
        };
        if self.now > *until {
            self.toast = None;
            return;
        }
        let text = text.clone();
        egui::Area::new(egui::Id::unique("toast"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -36.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::TOAST_BG)
                    .stroke(egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.7)))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(text).small());
                    });
            });
    }

    // ------------------------------------------------------------ switcher / windows

    pub(crate) fn switcher(&mut self, ctx: &egui::Context) {
        if self.crop_mode {
            // don't cover crop handles with prototype chrome
            return;
        }
        if self.switcher_collapsed {
            egui::Area::new(egui::Id::unique("switcher-min"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 58.0))
                .order(egui::Order::Foreground)
                .movable(true)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style())
                        .fill(theme::CHROME_BG)
                        .stroke(egui::Stroke::new(1.0, theme::ACCENT))
                        .show(ui, |ui| {
                            if ui.small_button("原型 ▸").clicked() {
                                self.switcher_collapsed = false;
                            }
                        });
                });
            return;
        }
        egui::Area::new(egui::Id::unique("switcher"))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 58.0))
            .order(egui::Order::Foreground)
            .movable(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::CHROME_BG)
                    .stroke(egui::Stroke::new(1.0, theme::ACCENT))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("原型").small().color(theme::ACCENT));
                            for p in [Preset::A, Preset::B, Preset::C] {
                                let text = match p {
                                    Preset::A => "A",
                                    Preset::B => "B",
                                    Preset::C => "C",
                                };
                                if ui.button(text).on_hover_text(p.label()).clicked() {
                                    self.preset = p;
                                    self.set_preset();
                                }
                            }
                            ui.separator();
                            if ui
                                .button(format!("工具列：{}", self.toolbar_style.label()))
                                .clicked()
                            {
                                self.toolbar_style = match self.toolbar_style {
                                    ToolbarStyle::Fixed => ToolbarStyle::Compact,
                                    ToolbarStyle::Compact => ToolbarStyle::Floating,
                                    ToolbarStyle::Floating => ToolbarStyle::Fixed,
                                };
                            }
                            if ui
                                .button(format!("清單：{}", self.list_style.label()))
                                .clicked()
                            {
                                self.list_style = match self.list_style {
                                    ListStyle::Rail => ListStyle::Filmstrip,
                                    ListStyle::Filmstrip => ListStyle::Drawer,
                                    ListStyle::Drawer => ListStyle::Rail,
                                };
                            }
                            if ui
                                .button(format!("密度：{}", self.density.label()))
                                .clicked()
                            {
                                self.density = self.density.next();
                            }
                            if ui
                                .button(format!("呈現：{}", self.presentation.label()))
                                .clicked()
                            {
                                self.presentation = self.presentation.next();
                            }
                            if ui.small_button("收起").clicked() {
                                self.switcher_collapsed = true;
                            }
                            if ui
                                .button(format!("字級：{}", self.font_scale.label()))
                                .clicked()
                            {
                                self.font_scale = match self.font_scale {
                                    FontScale::S => FontScale::M,
                                    FontScale::M => FontScale::L,
                                    FontScale::L => FontScale::S,
                                };
                            }
                        });
                        ui.label(
                            egui::RichText::new(
                                "Alt+1/2/3 換 preset · Alt+T 換工具列 · Alt+L 換清單",
                            )
                            .small()
                            .color(theme::MUTED),
                        );
                    });
            });
    }

    pub(crate) fn cheat_sheet(&mut self, ctx: &egui::Context) {
        if !self.cheat {
            return;
        }
        let mut open = self.cheat;
        egui::Window::new("快捷鍵與滑鼠入口")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(360.0, 150.0))
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.set_min_width(600.0);
                if self.crop_mode {
                    ui.label(
                        egui::RichText::new(
                            "裁切模式中：只有 Enter（套用）與 Esc（取消）有作用，其他動作暫時不可用。",
                        )
                        .color(theme::WARN),
                    );
                    ui.separator();
                }
                egui::Grid::new("cheat-grid")
                    .num_columns(3)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("動作").strong());
                        ui.label(egui::RichText::new("快捷鍵").strong());
                        ui.label(egui::RichText::new("滑鼠入口").strong());
                        ui.end_row();
                        for c in Cmd::ALL {
                            ui.label(c.label());
                            ui.label(c.shortcut());
                            ui.label(if c.enabled(self) {
                                "工具列／浮動控制有按鈕"
                            } else {
                                "（目前不可用）"
                            });
                            ui.end_row();
                        }
                    });
                ui.separator();
                ui.label(
                    egui::RichText::new("PDF 上／下一頁與影片播放控制：等 #7 里程碑定案後再加入。")
                        .small()
                        .color(theme::WARN),
                );
            });
        self.cheat = open;
    }

    pub(crate) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings {
            return;
        }
        let mut open = self.settings;
        egui::Window::new("設定")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(egui::pos2(360.0, 150.0))
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.set_min_width(540.0);
                ui.label(
                    egui::RichText::new("版面設定會自動記住，下次啟動沿用。")
                        .small()
                        .color(theme::MUTED),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("工具列").strong());
                    for t in [
                        crate::ToolbarStyle::Fixed,
                        crate::ToolbarStyle::Compact,
                        crate::ToolbarStyle::Floating,
                    ] {
                        if ui
                            .selectable_label(self.toolbar_style == t, t.label())
                            .clicked()
                        {
                            self.toolbar_style = t;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("目錄清單").strong());
                    for l in [
                        crate::ListStyle::Rail,
                        crate::ListStyle::Filmstrip,
                        crate::ListStyle::Drawer,
                    ] {
                        if ui
                            .selectable_label(self.list_style == l, l.label())
                            .clicked()
                        {
                            self.list_style = l;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("縮圖密度").strong());
                    for d in [crate::Density::S, crate::Density::M, crate::Density::L] {
                        if ui.selectable_label(self.density == d, d.label()).clicked() {
                            self.density = d;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("按鈕呈現").strong());
                    for p in [
                        crate::Presentation::Icon,
                        crate::Presentation::IconText,
                        crate::Presentation::Text,
                    ] {
                        if ui
                            .selectable_label(self.presentation == p, p.label())
                            .clicked()
                        {
                            self.presentation = p;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("字級").strong());
                    for f in [
                        crate::FontScale::S,
                        crate::FontScale::M,
                        crate::FontScale::L,
                    ] {
                        if ui
                            .selectable_label(self.font_scale == f, format!("{} pt", f.label()))
                            .clicked()
                        {
                            self.font_scale = f;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("目錄清單顯示").strong());
                    if ui.selectable_label(self.show_list, "顯示").clicked() {
                        self.show_list = true;
                    }
                    if ui.selectable_label(!self.show_list, "隱藏").clicked() {
                        self.show_list = false;
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                if ui
                    .button("回復預設（固定頂列／左欄／M／短標籤／14）")
                    .clicked()
                {
                    self.apply_settings(crate::settings::Settings::default());
                }
            });
        self.settings = open;
    }
}
