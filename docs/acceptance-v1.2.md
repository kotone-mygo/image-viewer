# v1.2 驗收紀錄

> 對應 [`docs/spec/v1.2.md`](spec/v1.2.md) §8 與 [`docs/spec/v1.1.md`](spec/v1.1.md) §8。
> **狀態：規格階段，尚未實作。** 這份文件先固定 gate、量測方法與 fixture；實作完成後把結果填進表格，沒跑的不寫成通過。

## 環境

- **量測平台**：Windows 11 測試建置（ADR-0005），Intel Iris Xe（Vulkan）、`D:\dev\image-viewer\samples`。
- **對照組**：Windows 內建相片，同一個資料夾、同樣的換圖操作。
- **baseline 平台**：WSL2／WSLg、llvmpipe（只記數字，不當 gate）。
- 量測前把 `D:\dev\image-viewer` 加入防毒排除，避免即時掃描污染 I/O。

## 量測方法

| 指標 | 方法 |
| --- | --- |
| 首畫面 | app 的 perf log（`IMAGE_VIEWER_PERF=1`）：指令時間 → `DisplayReady` 的 texture 上傳完成 |
| CPU | Windows 資源監視器，靜止 10 秒的平均；另記換圖 10 次的峰值 |
| 磁碟 | 資源監視器的讀寫 bytes／秒，配合 perf log 的 `read_bytes`／`writes` |
| I/O 計數 | perf log 的 `opens`／`stats`／`writes`：一次顯示渲染之前累計的開檔、`stat`、原子寫入次數（逐檔 `read_bytes` 與 `sibling_io` 仍未instrumented，量測時以資源監視器搭配判讀） |
| 工作集 | 工作管理員的記憶體（私人工作集），fit 穩定後與 100% 穩定後各記一次 |
| CPU baseline | `cargo xtask bench`（release、Linux），只做回歸比較 |

## 效能 gate

| 情境 | 目標 | 結果 |
| --- | --- | --- |
| **Prepared neighbour** 命中換圖 | 首畫面 ≤100 ms | 待量 |
| 24 MP JPEG 冷啟 | 首畫面 ≤300 ms | 待量 |
| 43 MP TIFF 冷啟（串流） | 首畫面 ≤1000 ms | 待量 |
| 43 MP TIFF 切 **Actual Size** | 首次 ≤1500 ms、第二次 ≤150 ms | 待量 |
| 換圖期間的目錄 I/O | `sibling_io = 0` | 待量 |
| 每次換圖的寫入 | `writes = 0` | 待量 |
| 靜止 CPU | < 單核 1%，重繪次數 0 | 待量 |
| RSS（fit 瀏覽 43 MP） | ≤250 MB | 待量 |
| RSS（43 MP **Actual Size**） | ≤500 MB | 待量 |
| 記憶體預算 | CPU 像素 ≤512 MB／process、VRAM ≤256 MB | 待量 |

## 功能回歸

- v1.1 的功能 matrix（PDF／JXL／AVIF／PSD／SVG／RAW／多頁 TIFF）在 WSLg 重跑，不得退化。
- v1 的編輯路徑（Rotation／Crop／Undo／Save As）與動畫播放不退化。
- 目錄：換圖時清單不得重新排序或跳動；外部新增檔案只在聚焦（60 秒節流）、重開資料夾或 **Save As** 後出現。
- 壞 magic 的檔案：清單先標為可開啟，選取失敗後才標 ⚠；需人工確認文案。

## Fixtures

全部放 `D:\dev\image-viewer\samples\perf\`，由 `.worktrees/_scratch/` 產生後經 `\\wsl.localhost` 由 Windows 端拉過去（`/mnt/d` 在 WSL 是唯讀）。

| 檔案 | 規格 | 用途 |
| --- | --- | --- |
| `perf-24mp.jpg` | 6000×4000、q90 | 冷啟、100% |
| `perf-43mp.tif` | 5088×8400、未壓縮 RGB（約 128 MB） | 串流 fit、Actual Size |
| `perf-43mp-lzw.tif` | 同上、LZW | 串流解壓 |
| `perf-8mp.png` | 3266×2449 | PNG 串流 |
| `perf-wide-12k.png` | 12000×400 | 超過 texture 上限的 tile 路徑 |
| `perf-bad-magic.jpg` | 副檔名 JPEG、內容不是 | 延後 magic 驗證 |
| `perf-folder/` | 200 檔（24 MP JPEG 與 8 MP PNG 混合） | 換圖 I/O、清單虛擬化 |

- 既有 `photo-24mp.jpg`／`gradient-8mp.png`／`small.tiff` 保留，當回歸樣本。
- 產生器併進 `xtask` 的 fixture 產生流程；大檔不進版控。

## 未驗證

- 所有效能數字（尚未實作）。
- 縮放品質的主觀評估（R27）。
- 200 檔 **Prepared neighbour** 的命中率（R30）。
- Windows 之外的平台數字（WSLg 只當 baseline）。
