# egui／eframe 0.38＋wgpu，單視窗

v1 的全部 UI 用 eframe 0.38.0 與 wgpu backend 實作，單一視窗、沒有分頁；影像顯示靠 CPU **Pyramid**／**Tile**，不依賴 GPU mipmap。這是為了用最短的路徑做出每天可用的檢視器：egui 直接支援 texture 上傳、`rfd` 開檔、CJK 字型與 Wayland／X11；iced 0.14 已 12 個月沒有 release 且綁 wgpu 27，GTK4 的無障礙與 IME 最成熟，但整個 UI 要重寫、又帶進 C 依賴。代價是 Wayland 收不到拖放、無障礙與 IME 有上游 bug、fractional scaling 下文字會漂移、eframe 綁 wgpu 30；這些都列為 v1 已知限制，不用自訂 renderer 或換框架繞過。

## Considered Options

- **glow backend**：有 mipmap，但 eframe 預設與研究 [#2](https://github.com/kotone-mygo/image-viewer/issues/2) 都建議 wgpu；只在 wgpu 路徑被卡死時當 escape hatch。
- **iced 0.14**：wgpu 27、已 12 個月沒有 release；遷移成本高於接受 egui 的缺口。
- **GTK4**：無障礙、IME、fractional scaling 最成熟，但整個 UI 重寫並引入 GTK／C 依賴，對個人使用的 v1 不值得。

## Consequences

- CPU **Pyramid** 是必要條件；decoded bytes 上限 1.5 GB、VRAM 256 MB，texture 上限（8192／downlevel 2048）由 **Tile** 與 fit 路徑處理。
- Wayland 不支援拖放，v1 以開檔對話框與 CLI 取代；X11 保留拖放。
- wgpu 版本跟 eframe 綁定（目前 30），升級要等 eframe。
