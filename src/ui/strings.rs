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
pub const UNDO_LABEL: &str = "復原";
pub const RATIO_FREE: &str = "自由";
pub const RATIO_ORIGINAL: &str = "原圖";
pub const RATIO_SQUARE: &str = "1:1";
pub const RATIO_4_3: &str = "4:3";
pub const RATIO_16_9: &str = "16:9";
pub const UNSAVED_TITLE: &str = "尚有未儲存的編輯";
pub const UNSAVED_BODY: &str = "要先另存新檔嗎？";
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
            format!("無法開啟 {name}：此版本尚未支援 {component}。"),
            Some(format!("{component} 會在 {hint} 加入。")),
        ),
        ViewerError::Unsupported { format, detail } => (
            format!(
                "無法開啟 {name}：不支援的 {} 變體（{detail}）。",
                format.display_name()
            ),
            Some("例：請先轉存為一般 TIFF 或 PNG。".to_owned()),
        ),
        ViewerError::Corrupt { .. } => (format!("無法開啟 {name}：檔案損壞或格式不符。"), None),
        ViewerError::ResourceLimit { limit, actual } => {
            let mp = if *actual > 1_000_000 {
                *actual / 1_000_000
            } else {
                *actual
            };
            let _ = limit;
            (
                format!("無法開啟 {name}：影像過大（{mp} MP，上限 375 MP）。"),
                Some("請先縮小影像再開啟。".to_owned()),
            )
        }
        ViewerError::External {
            tool, status: code, ..
        } => (
            format!(
                "無法開啟 {name}：{tool} 失敗（結束碼 {}）。",
                code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
            ),
            Some("詳情見日誌。".to_owned()),
        ),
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
