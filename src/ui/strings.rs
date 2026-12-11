//! Every user-visible string (spec §5.9). Kept here so a future i18n table has
//! one home; v1 is Traditional Chinese only.

pub const APP_TITLE: &str = "影像檢視器";
pub const EMPTY_DROP: &str = "或拖放檔案、或使用命令列參數";
pub const EMPTY_CLI_ONLY: &str = "或使用命令列參數";
pub const WAYLAND_WARNING: &str = "此環境（Wayland）不支援拖放：請用「開啟檔案」或命令列參數。";
pub const OPEN_FILE: &str = "開啟檔案";
pub const OPEN_FOLDER: &str = "開啟資料夾…";
pub const NO_RECENT: &str = "沒有最近檔案";
pub const RECENT: &str = "最近檔案";
pub const CLOSE: &str = "關閉";
pub const CANCEL: &str = "取消";
pub const APPLY: &str = "套用";
pub const DISCARD: &str = "捨棄";
pub const SAVE_AS: &str = "另存新檔";
pub const OVERWRITE: &str = "覆蓋";
pub const MORE: &str = "更多 ▾";
pub const SETTINGS: &str = "設定";
pub const HELP: &str = "快捷鍵說明";
pub const RESET_DEFAULTS: &str = "重設為預設";
pub const CROPPED: &str = "已裁切";
pub const SAVING: &str = "另存中…";
pub const SAVE_FAILED: &str = "另存失敗";
pub const DECODING: &str = "解碼中…";
pub const DIR_UNREADABLE: &str = "無法讀取目錄";
pub const ONE_FILE: &str = "一次只開一個檔案";
pub const CACHE_UNWRITABLE: &str = "縮圖快取無法寫入，本次不寫快取";
pub const THUMB_COUNT_SUFFIX: &str = "張";
pub const PAGE_LABEL: &str = "頁";
pub const PREVIEW_SUFFIX: &str = "（預覽）";
pub const JXL_ANIMATION_FIRST_FRAME: &str = "動畫 JXL：僅顯示第一格";
pub const UNDO_LABEL: &str = "復原";
pub const RATIO: &str = "比例";
pub const RATIO_FREE: &str = "自由";
pub const RATIO_ORIGINAL: &str = "原圖";
pub const RATIO_SQUARE: &str = "1:1";
pub const RATIO_4_3: &str = "4:3";
pub const RATIO_16_9: &str = "16:9";
pub const UNSAVED_TITLE: &str = "尚有未另存的編輯";
pub const UNSAVED_BODY: &str = "要先另存新檔嗎？";
pub const TOOLBAR_FIXED: &str = "固定頂列";
pub const TOOLBAR_COMPACT: &str = "精簡列＋更多";
pub const LIST_RAIL: &str = "左欄";
pub const LIST_FILMSTRIP: &str = "底部膠卷";
pub const LIST_DRAWER: &str = "抽屜";
pub const PRESENTATION_SHORT: &str = "短標籤";
pub const PRESENTATION_SHORT_FULL: &str = "短＋完整";
pub const PRESENTATION_FULL: &str = "只有完整";
pub const DIRECTORY_LIST: &str = "目錄清單";
pub const FILE_FALLBACK: &str = "檔案";
pub const CROP_X: &str = "X";
pub const CROP_Y: &str = "Y";
pub const CROP_W: &str = "W";
pub const CROP_H: &str = "H";
pub const HELP_COMMAND: &str = "指令";
pub const HELP_SHORTCUT: &str = "快捷鍵";
pub const HELP_MOUSE_ENTRY: &str = "滑鼠入口";
pub const HELP_ENABLED: &str = "啟用條件";
pub const HELP_SHORT: &str = "短標籤";
pub const HELP_NONE: &str = "（無）";
pub const HELP_MOUSE_ONLY: &str = "清單標頭、空狀態";
pub const IMAGE_FILTER: &str = "影像";
pub const SAVE_EXTENSION_ERROR: &str = "無法另存：請使用 .jpg 或 .png 副檔名";
pub const OVERWRITE_TITLE: &str = "覆蓋既有檔案？";
pub const OVERWRITE_SOURCE: &str = "這是原始檔案，覆蓋後無法復原。";
pub const OVERWRITE_OTHER: &str = "目標檔案已存在，覆蓋後無法復原。";
pub const SETTINGS_UI: &str = "介面";
pub const SETTINGS_BROWSE: &str = "瀏覽";
pub const SETTINGS_ABOUT: &str = "關於";
pub const TOOLBAR_LABEL: &str = "工具列";
pub const LIST_LABEL: &str = "清單位置";
pub const DENSITY_LABEL: &str = "密度";
pub const PRESENTATION_LABEL: &str = "按鈕呈現";
pub const FONT_LABEL: &str = "字級";
pub const SHOW_LIST_LABEL: &str = "顯示清單";
pub const SHOW_HIDDEN_LABEL: &str = "顯示隱藏檔";
pub const CACHE_PATH: &str = "快取路徑";
pub const LOG_PATH: &str = "日誌路徑";
pub const FONT_LICENSE: &str = "字型授權：SIL Open Font License 1.1（Noto Sans TC 子集）";
pub const HELP_AUDIT: &str = "每個鍵盤動作都有滑鼠入口；本表與工具列、Command::ALL 同源。";
pub const HELP_MOUSE: &str = "全域滑鼠規則";
pub const HELP_MOUSE_LINES: &[&str] = &[
    "滾輪：以游標為中心縮放，每格 1.1×，夾在 5%–1600%。",
    "pinch：以手勢中心縮放。",
    "左鍵或中鍵拖曳：平移；圖邊最多離開視窗 20%。",
    "雙擊畫布：在 Fit 與 Actual Size 之間切換。",
    "Esc 優先序：未存變更 > 設定 > 說明 > 裁切 > 抽屜 > 全螢幕。",
    "Enter 只在裁切模式套用。",
    "文字欄位有焦點時，全域快捷鍵停用（Esc／Enter 除外）。",
];

// ---------------------------------------------------------------- command table

use crate::core::Command;

pub fn command_short(command: Command, playing: bool) -> &'static str {
    match command {
        Command::Open => "Open",
        Command::Prev => "<",
        Command::Next => ">",
        Command::PagePrev => "Pg<",
        Command::PageNext => "Pg>",
        Command::ZoomIn => "+",
        Command::ZoomOut => "-",
        Command::Fit => "Fit",
        Command::Actual => "1:1",
        Command::RotateCw => "R>",
        Command::RotateCcw => "R<",
        Command::Crop => "Crop",
        Command::Undo => "Undo",
        Command::SaveAs => "Save",
        Command::Fullscreen => "Full",
        Command::ToggleList => "List",
        Command::Help => "?",
        Command::Settings => "Set",
        Command::PlayPause => {
            if playing {
                "Pause"
            } else {
                "Play"
            }
        }
    }
}

pub fn command_full(command: Command) -> &'static str {
    match command {
        Command::Open => "開啟檔案",
        Command::Prev => "上一張",
        Command::Next => "下一張",
        Command::PagePrev => "上一頁",
        Command::PageNext => "下一頁",
        Command::ZoomIn => "放大",
        Command::ZoomOut => "縮小",
        Command::Fit => "適合視窗",
        Command::Actual => "實際大小 100%",
        Command::RotateCw => "順時針旋轉",
        Command::RotateCcw => "逆時針旋轉",
        Command::Crop => "裁切",
        Command::Undo => "復原",
        Command::SaveAs => "另存新檔",
        Command::Fullscreen => "全螢幕",
        Command::ToggleList => "目錄清單",
        Command::Help => "快捷鍵說明",
        Command::Settings => "設定",
        Command::PlayPause => "播放／暫停",
    }
}

pub fn command_shortcut(command: Command) -> &'static str {
    match command {
        Command::Open => "Ctrl+O",
        Command::Prev => "←",
        Command::Next => "→",
        Command::PagePrev => "PageUp",
        Command::PageNext => "PageDown",
        Command::ZoomIn => "+",
        Command::ZoomOut => "-",
        Command::Fit => "F",
        Command::Actual => "1",
        Command::RotateCw => "R",
        Command::RotateCcw => "Shift+R",
        Command::Crop => "C",
        Command::Undo => "Ctrl+Z",
        Command::SaveAs => "Ctrl+S",
        Command::Fullscreen => "F11",
        Command::ToggleList => "Ctrl+B",
        Command::Help => "?",
        Command::Settings => "Ctrl+,",
        Command::PlayPause => "Space",
    }
}

pub fn command_mouse(command: Command) -> &'static str {
    match command {
        Command::Open => "頂列、空狀態大按鈕",
        Command::PagePrev | Command::PageNext => "頂列（multi_page）",
        Command::ZoomIn => "頂列、滾輪上、pinch",
        Command::ZoomOut => "頂列、滾輪下、pinch",
        Command::Fit | Command::Actual => "頂列、雙擊畫布",
        Command::PlayPause => "頂列（僅 Animation）",
        _ => "頂列",
    }
}

/// Enablement summary for the `?` overlay (spec §5.6).
pub fn command_when(command: Command) -> &'static str {
    match command {
        Command::Open | Command::Fullscreen | Command::Help | Command::Settings => "Empty／View",
        Command::Prev => "View；清單有上一張",
        Command::Next => "View；清單有下一張",
        Command::PagePrev => "View；multi_page；非第一頁",
        Command::PageNext => "View；multi_page；非最後一頁",
        Command::ZoomIn
        | Command::ZoomOut
        | Command::Fit
        | Command::Actual
        | Command::ToggleList => "View",
        Command::RotateCw | Command::RotateCcw => "View；可編輯 Still",
        Command::Crop => "View；可編輯 Still；非 1×1",
        Command::Undo | Command::SaveAs => "View；可編輯 Still；有編輯",
        Command::PlayPause => "View；Animation",
    }
}

pub fn command_tooltip(command: Command) -> String {
    format!("{}（{}）", command_full(command), command_shortcut(command))
}

pub fn recent_path_display(path: &std::path::Path) -> String {
    path.display().to_string()
}

pub fn count_label(n: usize) -> String {
    format!("{n} {THUMB_COUNT_SUFFIX}")
}

pub fn zoom_percent(percent: f32) -> String {
    format!("{:.0}%", percent * 100.0)
}

pub fn size_label(w: u32, h: u32) -> String {
    format!("{w}×{h}")
}

/// `W×H（預覽）` for RAW, `W×H` otherwise (spec §5.7).
pub fn size_label_for(format: crate::core::Format, w: u32, h: u32) -> String {
    if format == crate::core::Format::Raw {
        format!("{w}×{h}{PREVIEW_SUFFIX}")
    } else {
        size_label(w, h)
    }
}

pub fn saved_message(name: &str) -> String {
    format!("已另存 {name}")
}

pub fn cannot_open(name: &str) -> String {
    format!("無法開啟 {name}")
}

pub fn open_banner_first(name: &str, error: &crate::core::ViewerError) -> (String, Option<String>) {
    use crate::core::ViewerError;
    match error {
        ViewerError::Unavailable { component, hint } => (
            if *hint == "install" {
                format!("無法開啟 {name}：缺少 {component}。")
            } else if hint.starts_with("feature:") {
                format!("無法開啟 {name}：此 build 未包含 {component}。")
            } else {
                format!("無法開啟 {name}：此版本尚未支援 {component}。")
            },
            if *hint == "install" {
                Some("請安裝後再試。".to_owned())
            } else if let Some(feature) = hint.strip_prefix("feature:") {
                Some(format!("用 --features {feature} 重新建置。"))
            } else {
                Some(format!("{component} 會在 {hint} 加入。"))
            },
        ),
        ViewerError::Unsupported { format, detail } => (
            format!(
                "無法開啟 {name}：不支援的 {} 變體（{detail}）。",
                format.display_name()
            ),
            Some("例：請先轉存為一般影像。".to_owned()),
        ),
        ViewerError::Corrupt { .. } => (format!("無法開啟 {name}：檔案損壞或格式不符。"), None),
        ViewerError::ResourceLimit { limit, actual } => {
            let mp = if *actual > 1_000_000 {
                *actual / 1_000_000
            } else {
                *actual
            };
            let first = if limit.contains("MP") {
                format!("無法開啟 {name}：影像過大（{mp} MP，上限 {limit}）。")
            } else {
                format!("無法開啟 {name}：影像過大（超過 {limit}）。")
            };
            (first, Some("請先縮小影像再開啟。".to_owned()))
        }
        ViewerError::External {
            tool, status: code, ..
        } => {
            let first = match code {
                Some(code) => format!("無法開啟 {name}：{tool} 失敗（結束碼 {code}）。"),
                None => format!("無法開啟 {name}：{tool} 逾時。"),
            };
            (first, Some("詳情見日誌。".to_owned()))
        }
        ViewerError::Io { kind, .. } => (
            format!("無法開啟 {name}：{}。", io_reason(*kind, false)),
            Some("請確認檔案存在與權限。".to_owned()),
        ),
        ViewerError::Internal { .. } => (
            format!("無法開啟 {name}：解碼器發生內部錯誤。"),
            Some("詳情見日誌。".to_owned()),
        ),
    }
}

pub fn save_banner(name: &str, error: &crate::core::ViewerError) -> (String, Option<String>) {
    use crate::core::ViewerError;
    match error {
        ViewerError::Io { kind, .. } => (
            format!("無法另存為 {name}：{}。", io_reason(*kind, true)),
            Some("請確認目錄權限與磁碟空間。".to_owned()),
        ),
        other => {
            let (first, second) = open_banner_first(name, other);
            (first.replace("無法開啟", "無法另存為"), second)
        }
    }
}

pub fn io_reason(kind: std::io::ErrorKind, save: bool) -> &'static str {
    use std::io::ErrorKind::*;
    match kind {
        NotFound => {
            if save {
                "目錄不存在"
            } else {
                "檔案不存在"
            }
        }
        PermissionDenied => "權限不足",
        StorageFull => "磁碟空間不足",
        ReadOnlyFilesystem => "檔案系統唯讀",
        UnexpectedEof => "檔案被截斷",
        IsADirectory => "這是目錄",
        _ => "裝置錯誤",
    }
}

pub fn dialog_failed(detail: &str) -> String {
    format!("無法開啟對話框：{detail}")
}

pub fn dir_unreadable(path: &std::path::Path) -> String {
    format!("無法讀取目錄 {}", path.display())
}

pub fn dir_permission_hint() -> String {
    "請確認目錄存在與權限。".to_owned()
}

pub fn directory_title(count: usize) -> String {
    format!("{DIRECTORY_LIST} · {}", count_label(count))
}

pub fn config_corrupt(backup: &std::path::Path) -> String {
    let name = backup
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("設定檔損壞，已備份為 {name}，使用預設值")
}

pub fn config_unreadable(path: &std::path::Path, kind: std::io::ErrorKind) -> String {
    format!(
        "無法讀取設定檔 {}：{}",
        path.display(),
        io_reason(kind, false)
    )
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn every_command_has_a_complete_row() {
        assert_eq!(Command::ALL.len(), 19);
        for command in Command::ALL {
            assert!(!command_full(command).is_empty());
            assert!(!command_short(command, false).is_empty());
            assert!(!command_shortcut(command).is_empty());
            assert!(!command_mouse(command).is_empty());
            assert!(command_tooltip(command).contains(command_full(command)));
        }
    }

    #[test]
    fn banners_distinguish_timeout_and_memory_limits() {
        use crate::core::{Format, ViewerError};
        let timeout = ViewerError::External {
            tool: "pdftoppm",
            status: None,
            stderr_tail: "timeout".to_owned(),
        };
        assert!(open_banner_first("a.pdf", &timeout).0.contains("逾時"));
        let memory = ViewerError::ResourceLimit {
            limit: "1.5 GB",
            actual: 2_000_000_000,
        };
        let (first, _) = open_banner_first("a.psd", &memory);
        assert!(first.contains("1.5 GB") && !first.contains("375 MP"));
        let unavailable = ViewerError::unavailable_build(Format::Avif, "feature:avif");
        let (first, second) = open_banner_first("a.avif", &unavailable);
        assert!(first.contains("此 build 未包含 AVIF"));
        assert!(second.unwrap().contains("--features avif"));
    }
}
