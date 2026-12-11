# 影像檢視器

Linux 優先、個人使用的 Rust 影像檢視器。單一視窗、繁中介面、只假設 sRGB；v1 的實作契約是 [`docs/spec/v1.md`](docs/spec/v1.md)，v1.1 的 delta 規格是 [`docs/spec/v1.1.md`](docs/spec/v1.1.md)，架構理由見 [`docs/adr/`](docs/adr/)。

## v1.1 功能

v1.1 的 delta 規格見 [`docs/spec/v1.1.md`](docs/spec/v1.1.md)，驗收見 [`docs/acceptance-v1.1.md`](docs/acceptance-v1.1.md)。

- **新格式（全部唯讀）**：PDF（可換頁、可縮放，Actual Size＝96 dpi）、多頁 TIFF（可換頁、不同頁尺寸各自 Fit）、JPEG XL（靜態；動畫只顯示第一格）、AVIF（靜態；動畫 `Unsupported`）、PSD（composite）、SVG（按需重繪）、RAW（只讀內嵌預覽，不 demosaic）。
- **外殼**：19 個 **Command**（新增上一頁／下一頁）、狀態列頁碼與「（預覽）」、per-format 錯誤與安裝提示、MIME handler／預設、各格式目錄縮圖。
- 執行期新增 `poppler-utils`（PDF）；x86／x86_64 建置期需要 `nasm`（AVIF 的 `rav1d` asm）。
- 預設 build 仍不連結任何執行期 C 函式庫；`cargo build --no-default-features` 可在沒有 nasm 時建置（AVIF／PSD／RAW 變 `Unavailable`）。

## v1 功能

- **格式**：JPEG、PNG／APNG、WebP（含動畫）、GIF、BMP、TIFF（單頁可編輯）、ICO、QOI；EXIF Orientation 1–8 以座標映射套用。
- **瀏覽**：目錄清單（左欄／底部膠卷／抽屜）、自然排序、隱藏檔開關、最近檔案、上／下一張、256 px WebP 縮圖快取。
- **顯示**：Fit／Actual Size、5%–1600% 縮放、平移、全螢幕、16 px 透明棋盤格、CPU **Pyramid**／512² **Tile**、downlevel texture fallback。
- **動畫**：GIF／APNG／WebP 自動播放、播放／暫停；沒有 seek、沒有音訊。
- **編輯**：非破壞性 Rotation／Crop、Undo、會期內 Edit history、未存變更提示。
- **輸出**：Save As 只寫 JPEG（q90 4:4:4）或 PNG；保留 ICC 與 normalize 後的 EXIF。
- **外殼**：19 個 Command 全都有滑鼠入口、`?` 覆蓋層、設定持久化、兩種工具列、三種清單位置、三種密度／呈現／字級。

## 需求

- Linux（Wayland 或 X11；WSLg 可用）與 Rust 1.100 以上。
- PDF 需要 `poppler-utils`（`pdfinfo`／`pdftoppm`）；x86／x86_64 的預設 build 需要 `nasm ≥2.14`。
- 執行期需要 XDG portal（或 zenity）才能開檔案／另存對話框。

## 建置與執行

```sh
cargo build --release
cargo run -- [PATH]        # PATH 是檔案或目錄
cargo run -- --help
```

## 個人安裝

```sh
cargo xtask install        # ~/.local/bin、desktop entry、icon、MIME 預設
cargo xtask uninstall      # 保留 config／state／縮圖快取
```

desktop entry 使用安裝後的絕對路徑；MIME 登錄所有可開格式，PDF／SVG／RAW 只註冊 handler，不搶預設。

## 開發

```sh
scripts/check.sh                          # fmt＋clippy＋test＋文件檢查（spec §8.1 的 gate）
scripts/check.sh --fast                   # 只跑 fmt 與文件檢查（pre-commit 用）
cargo shot --view fit --image PATH        # 截圖到 .worktrees/_scratch/shots/（debug-only）
cargo xtask gen-fixtures [DIR] [--all]   # 產生測試影像（--all 含 100 MP）
cargo xtask bench                        # release；輸出 markdown
```

測試不需要網路或桌面。GUI 的截圖驗證用 `cargo shot`（`src/app/capture.rs`，只在 debug build 編譯，環境變數不是使用者契約；細節見 [`docs/agents/environment.md`](docs/agents/environment.md)）。

## 已知限制

見 spec §2.8、§5.10、§6.5.5 與 [`docs/acceptance-v1.1.md`](docs/acceptance-v1.1.md) 的「未驗證」段落。最常遇到的是：Wayland 收不到拖放；WSLg 是軟體 Vulkan，效能數字只當 baseline；無障礙與 IME 有上游 bug；沒有 Redo／Flip；PDF／JXL／AVIF／PSD／SVG／RAW 唯讀；RAW 只支援有內嵌預覽的 9 個家族。
