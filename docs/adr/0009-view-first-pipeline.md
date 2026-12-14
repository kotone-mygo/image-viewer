# 顯示管線以視圖為單位，不再保留全解析度 Pyramid

v1 把「整張全解析度 RGBA ＋ CPU Pyramid」當成管線的單位（原 ADR-0001）：開圖一律全解、level 0 常駐、fit 只是事後縮小。2026-12 用同一個資料夾與 Windows 內建相片比對，CPU、磁碟、記憶體都差一個量級，換圖時還整檔重讀與重掃目錄。v1.2 改成 view-first：顯示路徑一律以目標尺寸解碼（`max_dimension: Some(target)`；JPEG 走 reduced IDCT、PDF／SVG 按需 render、TIFF／PNG 逐 strip／row 串流），不保留 level 0、不建 Level；只有 Actual Size、放大與 Save As 才按需解全解析度，成品（**View render**）保留到換圖。預取改為產生可被開圖直接採用的 **Prepared neighbour**；目錄只在開資料夾、視窗重新聚焦（節流 60 秒）與 Save As 到當前目錄後掃描，且只做 `stat`。像素預算改成 per-process 512 MB CPU ＋ 256 MB VRAM。

## Considered Options

- **全解析度＋CPU Pyramid（原 ADR-0001，已實作）**：正確性強、GPU 縮放永遠 ≤2×，但成本與顯示需求無關。43 MP 一張就常駐 171 MB、解碼峰值 300 MB；換圖、預取、縮圖各解一次；fit 還要先從 level 0 做一次同尺寸的 box downsample。
- **只按需重解、不保留任何成品**：記憶體最低，但每次縮放、每次 Fit ↔ 100% 來回都重解；43 MP 每次 1–2 秒，體感比現在更差。
- **全面串流／帶狀 decode**：峰值記憶體最低，但 JPEG 沒有逐列 API（`jpeg-decoder` 只有整張 `decode()`），`image` 系 decoder 也只能整張；全面改寫換不到對應收益，所以只對 TIFF（`read_chunk_bytes`）與 PNG（`next_row`）做。
- **磁碟 Pyramid**（研究 [#4](https://github.com/kotone-mygo/image-viewer/issues/4)）：只在 >500 MP 或「重開大圖秒開」變成需求時才值得，留給 v2。

## Consequences

- Actual Size 對 43 MP 第一次要 1–1.5 秒，第二次命中快取；fit 瀏覽的常駐像素從 ~130 MB 降到 ~10 MB。
- fit 品質改由 reduced IDCT ＋ FIR 決定；1/8 縮放再放大會不會變軟要用 bench 檢查（spec v1.2 §7.1 R27）。
- 375 MP 上限保留，但只擋「單張全解析度」的路徑；fit 不再需要 1.5 GB。
- Pyramid／Level 從詞彙與契約移除；Tile 只保留給超過 texture 或上傳上限的 **View render**。
- 取消仍是合作式（ADR-0002 不變）；串流 decoder 在 strip／row 邊界增加檢查點，換圖不必等整張解完。
- 換圖不再掃描目錄；外部新增的檔案要等視窗重新聚焦（節流 60 秒）、重開資料夾或 Save As 後才出現在清單。
