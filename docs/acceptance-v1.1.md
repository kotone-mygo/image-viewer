# v1.1 驗收紀錄

> 對應 [`docs/spec/v1.1.md`](spec/v1.1.md) §8 與 [`docs/spec/v1.md`](spec/v1.md) §8。
> **狀態：v1.1 尚未實作。** 以下是驗收計畫；實作完成後把每一項的結果填進來，
> 沒跑的不寫成通過。格式對照 `docs/acceptance-v1.md`。

## 環境

- WSL2／WSLg（Ubuntu 26.04.1、x86_64、7.6 GiB、`/dev/dri` 不存在）。
- GPU：llvmpipe（software Vulkan，`max_texture_dimension_2d = 8192`，downlevel）。
- Rust 1.100.1；`CARGO_HOME` 在 repo 內（見 `docs/agents/environment.md`）。
- `poppler-utils 26.01.0-2ubuntu0.3`（`/usr/bin/pdftoppm`、`/usr/bin/pdfinfo`）。
- `nasm 3.01`（`/usr/bin/nasm`；`avif` 預設 build 的建置期需求）。
- 沒有原生 Linux 桌面、檔案管理器、`xdg-open`、GStreamer、libheif。

## 自動 gate

| 項目 | 結果 |
| --- | --- |
| `cargo fmt --check` | 待執行 |
| `cargo clippy --all-targets -- -D warnings` | 待執行 |
| `cargo test`（含 v1 回歸） | 待執行 |
| 預設 build（`avif`／`psd`／`raw` 開；需 nasm） | 待執行 |
| `--no-default-features`（AVIF／PSD／RAW → `Unavailable`） | 待執行 |
| `cargo xtask bench`（v1.1 案例） | 待執行 |
| `docs` 檢查（`python3 scripts/check-docs.py`） | 待執行 |

## 功能 matrix（WSLg）

| 格式 | open | thumb | Fit／Actual | zoom | page | 錯誤路徑 |
| --- | --- | --- | --- | --- | --- | --- |
| PDF | 待執行 | 待執行（第 1 頁） | 待執行 | 待執行（96 dpi） | 待執行 | 缺 poppler／加密／逾時 |
| JXL | 待執行 | 待執行 | 待執行 | 待執行（GPU） | — | 動畫 Warning／CMYK |
| AVIF | 待執行 | 待執行 | 待執行 | 待執行（GPU） | — | 動畫 Unsupported／feature 關 |
| PSD | 待執行 | 待執行 | 待執行 | 待執行（GPU） | — | 變體 Unsupported／panic→Corrupt |
| SVG | 待執行 | 待執行 | 待執行 | 待執行（重繪） | — | 壞 XML／ResourceLimit |
| RAW | 待執行 | 待執行 | 待執行 | 待執行（GPU） | — | 無 preview／feature 關 |
| TIFF 多頁 | 待執行 | 待執行 | 待執行 | 待執行 | 待執行 | YCbCr／CIELab |

## 手動 smoke

- [ ] PDF：換頁保留 zoom、`頁 3/12`、加密 PDF → `Unsupported`、400% 重繪不閃白。
- [ ] SVG：Fit → Actual Size → 400% → 回 Fit；外部 `<image href>` 不讀本機檔；超過 64 MP 不 abort。
- [ ] JXL：動畫檔第一格＋狀態列 Warning；CMYK → `Unsupported`。
- [ ] AVIF：動畫 → `Unsupported`；`irot` 檔顯示未旋轉（已知限制）；feature 關 → `Unavailable`。
- [ ] PSD：RGB8 composite 可看；CMYK／16-bit／ZIP → `Unsupported`；截斷檔 → `Corrupt`。
- [ ] RAW：有內嵌預覽的檔案可看、狀態列「（預覽）」；無預覽 → `Unsupported`。
- [ ] TIFF：多頁換頁、不同頁尺寸的 Fit；多頁時 Crop／Save As 停用。
- [ ] 目錄：新副檔名列舉、magic 不符標 ⚠、feature 關仍列出。
- [ ] 縮圖：PDF／RAW／SVG／AVIF／PSD／JXL 的預算與 ⚠ 行為。
- [ ] MIME：JXL／AVIF／PSD 預設；PDF／SVG／RAW 只 handler。
- [ ] v1 回歸：開檔／縮放／裁切／另存／動畫。

## Bench

- 待實作後補：24 MP JXL／AVIF／PSD／SVG、A4 PDF（150 dpi／100%／400%）、PDF 換頁、各格式縮圖、v1 baseline。
- 輸出記 CPU／GPU／RAM／OS／session／adapter texture limit／feature flags。
- WSLg 數字只當 baseline，不是 gate。

## Windows 測試建置（ADR-0005）

- 待實作後補：`cargo xtask windows`、啟動、adapter、開 JPEG／PNG、PDF → `Unavailable`。
- 不是支援平台；不出安裝檔、不簽章。

## 未驗證

- 原生 Linux／X11 拖放、launcher、檔案管理器預設程式。
- Windows 真桌面：`rfd`、拖放、DPI、全螢幕。
- RAW 真檔（目前完全沒有 fixture）、真 Photoshop 的 1057 `hasRealMergedData`。
- JXL 真動畫／CMYK／P3／100 MP；AVIF 4:2:0／4:2:2；PDF 加密／CJK／透明度。
- 原生 Linux＋硬體 GPU 的效能（R12）。
- MIME 預設／handler 在真實檔案管理器的行為。

## Fixtures

| 類別 | 位置 | 狀態 |
| --- | --- | --- |
| 小檔（PDF／JXL／AVIF／PSD／TIFF／SVG） | `tests/fixtures/`（≤64 KiB，附 `SOURCES.md`） | 待建立 |
| 大檔／真檔（24 MP JXL／AVIF、RAW、真 PSD、大 PDF／TIFF） | `.worktrees/_scratch/fixtures/`（不進版控） | 待作者提供 |
| v1 既有 | `cargo xtask gen-fixtures`／測試內生成 | 已完成 |
