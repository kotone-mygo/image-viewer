# 可縮放來源按需重繪，不建 Pyramid

v1.1 讓 SVG 與 PDF 在請求尺寸 render，而不是 decode 一次後靠 **Pyramid**／**Tile** 縮放：`Capabilities.scalable_render = true` 的來源走新的 `ViewRequest::Render { target: Size }`；`Engine` 以 `RenderRequest { max_dimension: Some(max(target.w, target.h)), quality: Full }` 呼叫 `frame()`；`select_level` 固定 level 0，**不建 Pyramid**；只有 render 結果超過 adapter texture 上限時才切 512² **Tile**。Fit 的 target 是 viewport 實體 px；**Actual Size** 是 SVG 的 scale 1.0 或 PDF 的 96 dpi；縮放的 target 是 Actual Size 的 target × zoom（5%–1600%）。重繪在 100 ms debounce 後觸發，連續縮放只保留最後一個 target；過期結果由 `request_view` 的 view 序號丟棄，舊畫面保留到新 `DisplayReady`。

v1 的 `Capabilities.scalable_render` 存在但沒有 consumer：所有 decoder 都回 `Capabilities::default()`，`frame()` 永遠收到 `max_dimension: None`。SVG 與 PDF 若只 render 一次再交給 raster 管線，高倍率一定變軟；PDF 的 `pdftoppm` 與 SVG 的 `resvg` 都便宜到可以按視圖重繪（SVG 24 MP 30–450 ms、PDF 150 dpi 一頁 28 ms），所以把「render 尺寸」變成 view 的一部分比建一條固定的高解析度 pyramid 更合理。

## Considered Options

- **按需重繪**（選定）：Fit／縮放／resize／Actual Size 都帶 target 重繪；sharp 到上限；代價是 engine 要處理重繪、取消與 per-scale 快取，PDF 每次重繪 spawn 子行程。
- **一次高解析 render＋Pyramid**：在 cap 內 render 一次（例如 SVG 64 MP、PDF 300 dpi），之後用既有 Pyramid／Tile；最簡單，但 64 MP SVG 佔 256 MB，且高倍率仍然是 GPU 放大。
- **只 render Fit 與 Actual Size**：兩個尺度，中間 zoom 用 GPU；比按需重繪簡單，但中間倍率軟，PDF 100% 與 Fit 之間來回也要重 render。

## Consequences

- `ViewRequest` 加 `Render { target }`；engine 對 scalable 來源跳過 Pyramid，`DisplayReady.size` 是實際 render 尺寸。
- 上限：SVG 16,384 px／邊、64 MP／次；PDF 600 dpi、64 MP／次。超過把 scale／dpi 夾住，由 GPU 放大；不報錯、不 abort。
- 快取：每個 scalable 來源保留目前＋上一個 scale，受 1.5 GB decoded 限制；PDF 另用 64 MB page cache（key 含 page 與 render scale）。
- PDF 的 100% 定義成 96 dpi（1 CSS px = 1/96 in；A4 794×1123），和 SVG 的 CSS px @96 dpi 對齊。
- render 失敗或 timeout 保留舊畫面＋banner；取消 PDF 時 SIGKILL＋`wait`。
- 512² 向量 tile 留給後續：v1.1 超過上限只夾住＋GPU 放大，不新增 tile render 介面。
- 風險 R23：高倍率重繪的延遲與記憶體；bench 要加 24 MP SVG 與 A4 PDF 的 100%／400% 案例。
