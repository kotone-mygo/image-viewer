# 單一 CPU pyramid 管線，GPU 只做有限縮放

v1 只有一套影像管線：decode 成 8-bit RGBA、在 CPU 建 pyramid、依顯示解析度選 level；整張圖可見時把 level 縮到視窗尺寸上傳一張 texture，放大檢視時才從 level 切 tile。這讓 GPU 的縮放永遠 ≤2×，同時避開 wgpu backend 沒有 mipmap、單張 texture 上限 8192 這兩個限制。代價是必須持有完整的 level 0，因此以 1.5 GB decoded bytes（約 375 MP）為硬上限，超過直接拒絕；串流／帶狀解碼與磁碟 pyramid 留給 v2。

## Considered Options

「display-res 優先＋帶狀解碼」（研究 [#2](https://github.com/kotone-mygo/image-viewer/issues/2)）要求每個點陣 decoder 都能吐帶狀資料，但 Tier 0 的 `image`／`jxl-oxide`／`psd` 都只能吐整張 buffer，換不到任何現成 decoder。「磁碟 pyramid」（研究 [#4](https://github.com/kotone-mygo/image-viewer/issues/4) 架構 C）只在 >500 MP 或「重開大圖要秒開」成為需求時才值得。
