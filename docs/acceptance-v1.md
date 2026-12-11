# v1 驗收紀錄（2026-12-09）

> 對應 [`docs/spec/v1.md`](spec/v1.md) §8。這份紀錄只描述**這一台機器**上實際跑過的東西；
> 沒有跑的不寫成通過。

## 環境

- WSL2／WSLg（Ubuntu 26.04.1、x86_64、7.6 GiB、`/dev/dri` 不存在）。
- GPU：llvmpipe（software Vulkan，`max_texture_dimension_2d = 8192`，downlevel）。
- Rust 1.100.1；`CARGO_HOME` 在 repo 內（唯讀的 `~/.cargo` 見 `docs/agents/environment.md`）。
- 沒有原生 Linux 桌面、檔案管理器、`xdg-open`、poppler-utils、GStreamer。

## 自動 gate

| 項目 | 結果 |
| --- | --- |
| `cargo fmt --check` | 通過 |
| `cargo clippy --all-targets -- -D warnings` | 通過 |
| `cargo test` | 82 tests 通過（61 lib＋2 CLI＋11 decoder＋8 engine） |
| `cargo build --release` | 通過；不需要系統套件 |
| 乾淨 checkout 的 `cargo build` | 以本 repo 的 workspace 驗證（依賴全為 Cargo） |

> v1 驗收時這三項是手動指令；自 2026-12-10 起改由 `scripts/check.sh` 一次執行。舊指令的 `--all-targets` 沒帶 `--workspace`，`xtask` 因此不在 gate 內，現在補上了。

測試涵蓋：Rect 夾邊、Orientation 1–8、Level 選擇、Command 啟用矩陣、自然排序、config 版本／損壞／`.bak`／`short_full`、state 裁剪、log 輪替、縮圖 key、thumbnail cache 路徑、JPEG／PNG／BMP／ICO／QOI／TIFF 解碼、EXIF Orientation、截斷檔、>375 MP 的 pre-decode gate、未來格式 `Unavailable`、GIF／APNG／動畫 WebP、16-bit／alpha／1×1、Save As 的旋轉＋裁切像素、JPEG／PNG metadata（ICC、Orientation=1、PixelX/Y、IFD1 斷開）、輸出 mode、tmp 清理、thumbnail lane 與磁碟 cache、目錄過濾與 magic mismatch、Engine fit／tile／frame／prefetch／wake-up／scan 序號、CLI `--help`／`--version`／未知選項。

## 手動 smoke（WSLg；當時用暫時的自截圖 hook，現在的等價工具是 `cargo shot`）

實際開過並看過以下畫面：

- 空狀態（無參數）：標題、`開啟檔案`、CLI／Wayland 提示、最近檔案、`開啟資料夾…`；沒有清單。
- Fit、Actual Size 100%（4000×900 PNG 以 **Tile** 顯示）、26%／82%／1600% 的狀態列比例。
- 左欄縮圖、底部膠卷、抽屜；S／M／L 密度；短／短＋完整／完整呈現；12／14／16 字級。
- 緊湊工具列（7＋更多）、完整工具列、動畫時出現 `Pause`。
- 透明 PNG 的 16 px 棋盤格。
- EXIF Orientation 6 的 JPEG：顯示尺寸 4×8（來源 8×4），縮圖也轉正。
- GIF 動畫：播放中、`Pause` 按鈕、2×2 素材置中。
- 裁切模式：裁切列、比例／X／Y／W／H、選取框、遮罩、把手；套用後狀態列「已裁切」，Save As 產生 200×100 PNG。
- 設定 modal（含背景遮罩）與 `?` 覆蓋層（17 列＋全域滑鼠規則）。
- `Unavailable`（JPEG XL）、`Corrupt`（截斷 PNG）、`ResourceLimit`（400 MP）三種 banner；清單 ⚠；狀態列訊息。
- config 損壞 → `config.toml.bak`＋預設值＋狀態列提示。

沒有在 GUI 實際點過（只做程式碼路徑檢查）：`rfd` 開檔／另存／資料夾對話框、`ConfirmUnsaved`／`ConfirmOverwrite` modal 的滑鼠流程、設定頁即時變更後重啟、30 分鐘 soak、原生 X11 拖放。

## Bench（release，WSLg；不是 release gate）

`cargo xtask bench`，2026-12-09，llvmpipe。8／24／100 MP 為合成 gradient：

| case | pixels | fit ms | tile ms（單一 512²） | thumb ms（24 MP） |
| --- | --- | --- | --- | --- |
| 8 MP | 7,998,434 | 36.9 | 4.5 | 22.4 |
| 24 MP | 24,000,000 | 115.6 | 3.7 | 58.8 |
| 100 MP | 100,000,000 | 345.3 | 3.2 | 215.3 |

- 24 MP fit 115.6 ms（target ≤600 ms）、100 MP fit 345.3 ms（target ≤4 s）、24 MP 縮圖 58.8 ms（target ≤300 ms）。
- Actual Size 100 MP／1920×1080：CPU 渲染 12.3 fps（81.6 ms/幀、42 tiles/幀、單 tile 1 MB）；低於 ≥30 fps target，列為 WSLg baseline，不是 gate。
- Animation 512² fit：0.12 ms/幀 CPU 渲染（不含 UI 時鐘或 decode I/O）。
- 這些數字只代表 WSLg／software Vulkan；原生 Linux＋硬體 GPU 的 baseline 仍列 §7.2 #1。

## Windows 測試建置（2026-12-10；不是 release gate）

Windows 11 26200（x64）、Intel Iris Xe（i5-1235U）。exe 由 `x86_64-pc-windows-gnu` 交叉編譯、`strip` 後 **31.0 MB**，`cargo xtask windows` 放到 `D:\dev\image-viewer\image-viewer.exe`（ADR-0005）。

| 項目 | 結果 |
| --- | --- |
| 啟動、視窗 | 有視窗：`oriented-6.jpg — 影像檢視器`，`Responding=True` |
| adapter | 預設 Vulkan：Intel(R) Iris(R) Xe Graphics、`texture_limit=8192`；`WGPU_BACKEND=dx12` 也拿到同一顆、8192（不是 WSLg 的 downlevel 2048）。8192 代表這一輪**沒有**觸發 **Tile** fallback，那條路徑仍只有 WSLg 的證據 |
| 開檔 | `oriented-6.jpg` 解碼成功（8×4、1 frame）；`gradient-8mp.png` 可顯示 |
| 狀態路徑 | `D:\temp\image-viewer\state\state.toml` 與 `cache\` 已實際寫出（日誌 `state\log\latest.log`）；`config\config.toml` 只在改設定後才會出現，這一輪沒改，所以沒看到 |
| bench（CPU-only，release） | 8 MP fit 23.6 ms；24 MP 86.8／縮圖 41.0；100 MP 237.1／縮圖 178.2；Actual Size 100 MP 24.7 fps（42 tiles/幀） |

沒有在 Windows 上實際點過：`rfd` 原生開檔／另存對話框、拖放、全螢幕、DPI 縮放、動畫播放、Crop／Save As 流程、隱藏檔開關（Windows 上只認 dotfile）。這些留給下一次手動 smoke，也記在 spec §7.2 #22。`--help` 的繁中輸出在預設 CP950 主控台會亂碼，`chcp 65001` 之後正常（已驗證）。

> 2026-12-11：smoke 工具換成 `scripts/win.sh`（`run [檔案]`／`stop`／`log [N]`／`shot [NAME]`），截圖寫到 `D:\temp\image-viewer\shots\`、WSL 從 `/mnt/d/...` 讀；bench 由 `cargo xtask windows --bench` 一次跑完並寫出 `bench-windows.md`。

## 未驗證／待原生機

- §8 標 `[原生]` 的 launcher、檔案管理器預設程式、X11 拖放。
- `rfd` 的 XDG portal／zenity 行為（WSLg 沒有檔案管理器與 portal；失敗會走狀態列提示）。
- 無障礙、IME、fractional scaling、原生 Wayland session。
- TIFF YCbCr／CIELab 的 `Unsupported` 實機 fixture（程式碼有分支，但沒有可產生的 fixture）。
- JPEG CMYK 的顏色準確度（實作採常見的 inverted CMYK 近似）。
- 10k 檔目錄的首屏、512 MB 縮圖快取 GC 的實測、30 分鐘記憶體 soak。
- `Saving` 中的關窗延後、`ConfirmUnsaved` 的完整三按鈕流程（僅程式碼審查）。

## 已知取捨

- 抽屜用非 modal 的 egui `Window`（可拖曳標題列、有 `關閉` 與 X），不是無邊框浮板；仍不鎖畫布、不加遮罩。
- 底部膠卷的檔名疊在縮圖下緣（固定 `density + 40` 高度內），不是縮圖下方另一行。
- `presentation = full` 在窄視窗會讓固定工具列自動換行、頂列變高；這是 `horizontal_wrapped` 的直接結果。
- bench 另有 100 MP／1920×1080 的 30 幀平移 CPU 渲染與 512² 動畫 60 幀 CPU 渲染；不是 UI vsync 或 decoder 端到端 fps。
- **預載 ±1 張 fit level**：idle 300 ms 後對前／後一張排 fit 預載（獨立 prefetch lane，bounded 2、≤16 MB target）；新圖 `Opened` 時若 target 相同就重用該 texture。只涵蓋 fit 模式與相鄰兩張，不含 Actual Size tile。
- 契約新增 `SourceMeta.size`、`ThumbReady.size`、`PreloadReady` 與 additive 的 `Engine::set_edits`／`set_wake`／`try_request_frame`／`try_prefetch`；`docs/spec/v1.md` §3.2 已同步。
