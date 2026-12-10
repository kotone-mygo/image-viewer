# Page 是 ImageSource 的 frame，換頁是一個新的 Generation

v1.1 把多頁文件（PDF、多頁 TIFF）的每一頁映射成 `ImageSource` 的一個 frame：`frame_count` 是總頁數、`frame(i)` 是第 i 頁、`Capabilities.multi_page = frame_count > 1`。`SourceMeta` 增加 `page: u32`，描述的是**當前頁**；`ImageSource` 增加 `page_meta(index)`，在 decode 前提供該頁的 size／orientation／ICC（預設回 `meta().clone()`）。換頁呼叫 `Engine::request_page(gen, page)`：驗證頁碼、**遞增 `Generation`**、取消舊頁工作，取得 `page_meta` 後送 `Event::PageChanged { gen, meta }`；UI 收到後保留 Fit／Actual 模式、重算 fit／tile，舊頁畫面保留到新頁 `DisplayReady`。`Opened` 仍只給檔案第一次開啟。

這樣選是因為 v1 已經有「每換一張圖就遞增 Generation、worker 在檢查點比對」的取消模型；把「一頁」視為「一張圖」可以完整重用那套模型，不需要在每個事件與請求上加 page token，也不需要新的 `PageSource` trait。代價是 `SourceMeta`／`ImageSource`／`Engine`／`Event` 的契約變更，以及 UI 要區分「Opened（重置）」與「PageChanged（保留模式）」。

## Considered Options

- **每頁一個 generation**（選定）：重用 v1 的取消與載入流程；`page_meta` 讓不同尺寸的頁在 decode 前就有 size，engine 的 `frame.size() == meta.size` 不變量照舊成立；`FrameReady` 不需要新增 `size`。
- **同一個 generation＋page token**：`Generation` 維持「每個檔案」的語意，`ViewRequest`／`FrameReady`／`TileReady` 都要加 `page`，engine 用 `(gen, page)` 過濾；`SourceMeta` 只描述 page 0，不同尺寸的頁需要放寬 engine 的尺寸檢查。
- **另開 PageSource API**：不改 `ImageSource`，用新 trait 管頁數／換頁；契約變更大，v1 的 engine 與 cache 都要重接。

## Consequences

- `SourceMeta` 加 `page`；`ImageSource` 加 `page_meta`；`Engine` 加 `request_page`；`Event` 加 `PageChanged`。這些都是 v1.1 的契約變更，實作前要先改 spec（已完成）。
- `SourceMeta.size` 是當前頁、套用 Orientation 前的尺寸；PDF 的 size 是 96 dpi 的頁面像素尺寸（A4 → 794×1123）。
- 多頁 TIFF 的 `editable = false`；單頁 TIFF 維持可編輯；PDF 永遠唯讀。
- PDF 的 page cache 是 64 MB LRU、key 含 page 與 render scale、計入 1.5 GB decoded；TIFF 不需要 page cache。
- 指令表從 17 變成 19：`PagePrev`／`PageNext`、PageUp／PageDown、`Pg<`／`Pg>`；狀態列顯示 `頁 3/12`。不做 CLI `--page`。
- 換頁不是換檔：「上一張／下一張」仍換檔案；「上一頁／下一頁」只換頁。
