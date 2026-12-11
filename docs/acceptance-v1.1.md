# v1.1 驗收紀錄

> 對應 [`docs/spec/v1.1.md`](spec/v1.1.md) §8 與 [`docs/spec/v1.md`](spec/v1.md) §8。
> **狀態：v1.1 已實作；2026-12-11 在下方環境跑過自動 gate、引擎整合測試與
> WSLg 截圖 smoke。** 沒跑的不寫成通過；最後一節列出未驗證項。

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
| `scripts/check.sh`（fmt、clippy `--workspace`、test、文件檢查） | **通過**（2026-12-11） |
| 預設 build（`avif`／`psd`／`raw` 開；需 nasm） | **通過** |
| `--no-default-features`（AVIF／PSD／RAW → `Unavailable`） | **通過**（build＋`cargo test --lib`） |
| `cargo xtask bench`（v1.1 案例） | **已記錄**（見下方 Bench） |

測試數：lib 165、`tests/cli` 2、`tests/decoders` 13、`tests/engine` 12；
default 與 `--no-default-features` 都全過。新增的 feature-off 測試確認
AVIF／PSD／RAW 在關閉時回 `Unavailable { hint: "feature:…" }`。

## 功能 matrix（WSLg）

| 格式 | open | thumb | Fit／Actual | zoom | page | 錯誤路徑 |
| --- | --- | --- | --- | --- | --- | --- |
| PDF | ✅（`cargo shot`） | ✅ 單元＋bench 34 ms | ✅ 96 dpi＝794×1123 | ✅ Fit／100%／400%（引擎＋單位測試） | ✅ 引擎整合測試 12 頁換頁 46 ms | ✅ 加密 → `Unsupported`、缺 poppler → `Unavailable`、壞檔 → `Corrupt`（測試） |
| JXL | ✅（`cargo shot` 8 MP） | ✅ 858 ms，256 px | ✅ | ✅ 200% 截圖 | — | 動畫第一格＋Warning（agent smoke）；壞檔 → `Corrupt` |
| AVIF | ✅（`cargo shot` 24 MP） | ✅ 307 ms | ✅ | ✅ 18% Fit | — | 動畫／壞檔 → `Unsupported`／`Corrupt`（測試） |
| PSD | ✅（`cargo shot` RGB8） | ✅ 172 ms | ✅ | ✅（引擎 Fit） | — | 變體 `Unsupported`、panic→`Corrupt`、24 MP 122 ms（測試） |
| SVG | ✅（`cargo shot`，含中文與 `data:` image） | ✅ 1 ms | ✅ Fit／Actual | ✅ 按需重繪；>8192 切 512² tile（12000×400 `cargo shot`） | — | 壞 XML → `Corrupt`、外部 href 不讀、上限夾住（測試） |
| RAW | ✅ 路徑與錯誤映射（測試） | ⚠ 無真檔 | — | — | — | 無 preview → `Unsupported`；真檔未驗證 |
| TIFF 多頁 | ✅（`cargo shot`，狀態列 `頁 1/3`） | ✅ 第 1 頁 | ✅ 各頁尺寸不同 | ✅ | ✅ 引擎整合測試換到第 2／3 頁 | YCbCr／CIELab → `Unsupported`（測試） |

## 手動 smoke

- [x] PDF：`cargo shot` 顯示 A4 第 1 頁、狀態列 `頁 1/12`；引擎測試換頁保留
      generation／重算 fit；400% 重繪 144 ms（release bench）。
- [x] SVG：Fit → 引擎 Render 200×100 → 回到上一 scale（快取）；外部 href
      不讀本機檔；超過上限不 abort；12000×400 在 8192 texture 上限下切成
      512² tile 並顯示（`cargo shot`）。
- [x] JXL：動畫檔第一格＋狀態列 Warning（agent smoke）；orient-6 只旋轉一次。
- [x] AVIF：24 MP 可看；動畫 → `Unsupported`（測試）。
- [x] PSD：RGB8 composite 可看；CMYK／16-bit／ZIP → `Unsupported`；截斷 →
      `Corrupt`（測試）。
- [ ] RAW：目前沒有真檔，只有錯誤路徑與合成轉換測試。
- [x] TIFF：多頁換頁、不同頁尺寸、多頁時 Crop／Save As 停用（引擎測試＋
      `capabilities.editable == false`）。
- [x] 目錄：新副檔名列舉、magic 不符標 ⚠、feature 關仍列出（測試）。
- [x] 縮圖：PDF／SVG／AVIF／PSD／JXL 的 bench 時間在預算內（JXL 858 ms ≤1.5 s）。
- [ ] MIME：程式與 desktop 檔已改成 handler／default 兩段；真實檔案管理器的
      行為未驗證（沒有原生桌面）。
- [x] v1 回歸：`scripts/check.sh` 與 `tests/engine` 的開檔／縮放／裁切／另存／
      動畫全過。

## Bench

`cargo xtask bench`（release、WSLg、llvmpipe；2026-12-11）：

| 案例 | 結果 |
| --- | --- |
| JXL 8 MP | 893 ms（decode，含 open） |
| JXL 8 MP 縮圖 | 822 ms |
| JXL 24 MP（noise-24mp） | 1730 ms（target 1500；WSL baseline，偏緊） |
| JXL 24 MP 縮圖 | 1598 ms（budget 1500；同上） |
| AVIF 24 MP | 296 ms |
| AVIF 24 MP 縮圖 | 325 ms |
| PSD 24 MP | 137 ms |
| PSD 24 MP 縮圖 | 191 ms |
| SVG 24 MP | 151 ms |
| SVG 24 MP 縮圖 | 1 ms |
| PDF A4 150 dpi | 45 ms（878×1241） |
| PDF A4 100%（96 dpi） | 35 ms（794×1123） |
| PDF A4 400% | 156 ms（3177×4492） |
| PDF 縮圖 | 21 ms（182×256） |
| PDF 換頁（2/12） | 46 ms |
| v1 baseline 8／24／100 MP fit | 35.7／106.7／381.6 ms |

輸出記 CPU／RAM／OS／session／adapter texture limit／feature flags／依賴版本。
WSLg 數字只當 baseline，不是 gate。

## Windows 測試建置（ADR-0005）

- 交叉建置：`cargo check --offline --target x86_64-pc-windows-gnu` **通過**
  （2026-12-11，3m52s；含 `rav1d` 的 nasm 組譯與全部新解碼器）。
- PDF 在 Windows 因沒有 `pdftoppm` → `Unavailable`（runtime probe）。
- 不是支援平台；不出安裝檔、不簽章。

## 未驗證

- 原生 Linux／X11 拖放、launcher、檔案管理器預設程式、MIME handler 行為。
- Windows 真桌面：`rfd`、拖放、DPI、全螢幕（交叉建置通過不代表跑過）。
- RAW 真檔：9 家族、ORF／SRW、Orientation=6、截斷檔（本機完全沒有真檔）。
- 真 Photoshop PSD 的 1057 `hasRealMergedData`；目前只用合成 fixture。
- JXL 真動畫／CMYK／P3／100 MP；AVIF 4:2:0／4:2:2 與真 `irot` 檔；
      PDF 加密／CJK／透明度／大掃描（encrypted 已用 fixture 驗證）。
- 原生 Linux＋硬體 GPU 的效能與 tile 切分（R12）；只在 8192 的 llvmpipe
      驗證過。
- 取消 PDF 子行程：generation 變更時會 SIGKILL＋wait（`decode::cancel`），
      但沒有針對 10 s timeout 的實機測試。
- 記憶體 1.5 GB 總量：各層（Pyramid、scalable cache、PDF page cache、
      JXL tracker）各自有上限，沒有跨層共用會計，未做壓力驗證。

## Fixtures

| 類別 | 位置 | 狀態 |
| --- | --- | --- |
| 小檔（PDF／JXL／AVIF／PSD／TIFF／SVG） | `tests/fixtures/`（≤64 KiB，附 `SOURCES.md`） | 未進版控；測試改用 `.worktrees/_scratch/research-*` 的樣本，缺檔時跳過 |
| 大檔／真檔（24 MP JXL／AVIF、RAW、真 PSD、大 PDF／TIFF） | `.worktrees/_scratch/research-*` | 本機有 JXL／AVIF／PSD／TIFF／SVG／PDF；RAW 沒有真檔 |
| v1 既有 | `cargo xtask gen-fixtures`／測試內生成 | 已完成 |
