//! Throwaway GPUI vertical-slice prototype (wayfinder ticket #42).
//!
//! This is not product code. It exists only to answer whether gpui 0.3.0 +
//! gpui-base can carry the image viewer's UI on a real WSLg window. The
//! question, controls, and prototype findings are tracked in README.md and on
//! the ticket.

mod app;
mod images;

use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::base::input::InputState;
use gpui_kit::base::{ColorTokens, Theme, ThemeAppearance};
use gpui_kit::*;

use app::ProtoApp;

fn default_samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/samples")
}

fn apply_theme(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    theme.appearance = ThemeAppearance::Dark;
    let mut colors = ColorTokens::dark();
    colors.background = rgb(0x141414).into();
    colors.foreground = rgb(0xd8d8d8).into();
    colors.surface = rgb(0x1e1e1e).into();
    colors.surface_foreground = rgb(0xd8d8d8).into();
    colors.primary = rgb(0x4a9eff).into();
    colors.primary_foreground = rgb(0x141414).into();
    colors.secondary = rgb(0x242424).into();
    colors.secondary_foreground = rgb(0xd8d8d8).into();
    colors.muted = rgb(0x242424).into();
    colors.muted_foreground = rgb(0x8f8f8f).into();
    colors.accent = rgb(0x4a9eff).into();
    colors.accent_foreground = rgb(0x141414).into();
    colors.destructive = rgb(0xe06c5c).into();
    colors.destructive_foreground = rgb(0xd8d8d8).into();
    colors.border = rgb(0x242424).into();
    colors.input = rgb(0x242424).into();
    colors.ring = rgb(0x4a9eff).into();
    theme.tokens.colors = colors;
    theme.tokens.typography.sans = "Noto Sans TC".into();
}

fn cpu_ticks() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let after_comm = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = after_comm.split_whitespace().collect();
    let utime = fields.get(11)?.parse::<u64>().ok()?;
    let stime = fields.get(12)?.parse::<u64>().ok()?;
    Some(utime + stime)
}

fn spawn_idle_probe() {
    std::thread::spawn(|| {
        let mut last_renders = 0;
        let mut last_ticks = cpu_ticks().unwrap_or(0);
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let renders = app::render_count();
            let ticks = cpu_ticks().unwrap_or(last_ticks);
            log::info!(
                "idle probe: renders={renders} (+{}) cpu_ticks={ticks} (+{})",
                renders.saturating_sub(last_renders),
                ticks.saturating_sub(last_ticks),
            );
            last_renders = renders;
            last_ticks = ticks;
        }
    });
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(default_samples_dir);
    let entries = images::load_dir(&dir);
    log::info!(
        "GPUI slice prototype: {} images from {}",
        entries.len(),
        dir.display()
    );
    spawn_idle_probe();

    gpui_kit::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let font = Cow::Borrowed(
                include_bytes!("../assets/fonts/NotoSansTC-subset.ttf").as_slice(),
            );
            if let Err(err) = cx.text_system().add_fonts(vec![font]) {
                log::error!("add_fonts failed: {err:#}");
            }
            apply_theme(cx);
            app::bind_keys(cx);
            log::info!("GPUI slice prototype started; compositor={:?}", cx.compositor_name());

            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(820.), px(520.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("[GPUI 原型] 影像檢視器".into()),
                        ..Default::default()
                    }),
                    app_id: Some("image-viewer".into()),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let input_x = cx.new(|cx| InputState::new(window, cx).default_value("0"));
                    let input_y = cx.new(|cx| InputState::new(window, cx).default_value("0"));
                    let input_w = cx.new(|cx| InputState::new(window, cx).default_value("1"));
                    let input_h = cx.new(|cx| InputState::new(window, cx).default_value("1"));
                    let view = cx.new(|cx| {
                        ProtoApp::new(entries, input_x, input_y, input_w, input_h, cx)
                    });
                    let focus = view.read(cx).initial_focus();
                    window.focus(&focus, cx);
                    view
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
