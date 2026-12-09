use std::path::PathBuf;

use crate::{Density, FontScale, ListStyle, Presentation, ToolbarStyle};

/// User-owned layout preferences. Persisted between runs; the prototype's
/// switcher bar writes the same fields, so both surfaces stay in sync.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Settings {
    pub(crate) toolbar: ToolbarStyle,
    pub(crate) list: ListStyle,
    pub(crate) density: Density,
    pub(crate) presentation: Presentation,
    pub(crate) font: FontScale,
    pub(crate) show_list: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            toolbar: ToolbarStyle::Fixed,
            list: ListStyle::Rail,
            density: Density::M,
            presentation: Presentation::Icon,
            font: FontScale::M,
            show_list: true,
        }
    }
}

fn config_path() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(
                PathBuf::from(dir)
                    .join("image-viewer")
                    .join("prototype.conf"),
            );
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(
        PathBuf::from(home)
            .join(".config")
            .join("image-viewer")
            .join("prototype.conf"),
    )
}

pub(crate) fn load() -> Settings {
    let mut s = Settings::default();
    let Some(path) = config_path() else { return s };
    let Ok(text) = std::fs::read_to_string(path) else {
        return s;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "toolbar" => {
                s.toolbar = match value {
                    "compact" => ToolbarStyle::Compact,
                    "floating" => ToolbarStyle::Floating,
                    _ => ToolbarStyle::Fixed,
                }
            }
            "list" => {
                s.list = match value {
                    "filmstrip" => ListStyle::Filmstrip,
                    "drawer" => ListStyle::Drawer,
                    _ => ListStyle::Rail,
                }
            }
            "density" => {
                s.density = match value {
                    "S" => Density::S,
                    "L" => Density::L,
                    _ => Density::M,
                }
            }
            "presentation" => {
                s.presentation = match value {
                    "icon" => Presentation::Icon,
                    "text" => Presentation::Text,
                    _ => Presentation::IconText,
                }
            }
            "font" => {
                s.font = match value {
                    "12" => FontScale::S,
                    "16" => FontScale::L,
                    _ => FontScale::M,
                }
            }
            "show_list" => s.show_list = value == "true",
            _ => {}
        }
    }
    s
}

pub(crate) fn save(s: &Settings) {
    let Some(path) = config_path() else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let toolbar = match s.toolbar {
        ToolbarStyle::Fixed => "fixed",
        ToolbarStyle::Compact => "compact",
        ToolbarStyle::Floating => "floating",
    };
    let list = match s.list {
        ListStyle::Rail => "rail",
        ListStyle::Filmstrip => "filmstrip",
        ListStyle::Drawer => "drawer",
    };
    let density = match s.density {
        Density::S => "S",
        Density::M => "M",
        Density::L => "L",
    };
    let presentation = match s.presentation {
        Presentation::Icon => "icon",
        Presentation::IconText => "icontext",
        Presentation::Text => "text",
    };
    let font = match s.font {
        FontScale::S => "12",
        FontScale::M => "14",
        FontScale::L => "16",
    };
    let body = format!(
        "# image-viewer prototype settings (#6)\ntoolbar={toolbar}\nlist={list}\ndensity={density}\npresentation={presentation}\nfont={font}\nshow_list={}\n",
        s.show_list
    );
    let _ = std::fs::write(path, body);
}
