# GPUI 的影像顯示、自訂繪製與重繪模型

- **研究票**：[kotone-mygo/image-viewer#30](https://github.com/kotone-mygo/image-viewer/issues/30)（地圖 [#28](https://github.com/kotone-mygo/image-viewer/issues/28)）
- **日期**：2026-12-15
- **版本**：**gpui 0.3.0**（crates.io 2026-12-09 發佈；git tag `v0.3.0` = `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`，repo `zed-industries/gpui`）。同版的分割 crate：`gpui_platform`、`gpui_platform_linux`、`gpui_platform_windows`、`gpui_renderer_wgpu`、`gpui_renderer_d3d11`。依賴 `wgpu 31.0.1`、`image ^0.25.1`（本機鎖在 0.25.10）。
- **範圍**：對照本工作區的 `src/app/viewer.rs`、`src/render/mod.rs` 與 `docs/spec/v1.md`／`v1.2.md`，回答影像呈現、互動、預算、重繪、截圖與後端的問題。不寫產品程式碼。
- **方法**：只採 primary sources——crates.io API、官方 gpui git tag `v0.3.0` 的原始碼與 `docs/`、本專案的 spec 與現行 UI 程式碼。另有本機量測：`scripts/env-probe.sh`、既有運行 log 的 wgpu adapter 行，以及一支 headless gpui probe（見 §6.4）。
- **限制**：沒有在 WSLg 開真正的 gpui 視窗，也沒有跑 `cargo test`／原型；WSLg 視窗與輸入、以及 lavapipe 上的實際「視窗」呈現都是原始碼推論；lavapipe 的 headless 呈現已由 probe 實證（§6.4）。gpui 是 pre-1.0，0.3.0 的 API 隨時可能 breaking（[README](https://github.com/zed-industries/gpui/blob/v0.3.0/README.md)）。

---

## 0. 結論摘要

**gpui 可以承接 v1.2 的顯示需求，但它的影像模型和 egui 不同：gpui 沒有「上傳一張 texture、之後更新它」的 API，只有「把一個 `RenderImage` 放進 sprite atlas 並畫出來」。** 這對 v1.2 的 512² tile、顯示尺寸 render、可見性過濾其實是相容的；真正需要重新設計的是**預算歸屬、tile 上傳時機、棋盤格，以及截圖工具**。

| 問題 | 結論 | 主要證據 |
| --- | --- | --- |
| 動態 RGBA8／tile 進入 GPU | 以 `RenderImage`（CPU 端 BGRA8）交給 `img` 或 `Window::paint_image`；第一次畫時自動進 atlas；**沒有 texture handle、不能原地更新**；新內容＝新 `ImageId` | [`RenderImage`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/assets.rs#L43-L70)、[`paint_image`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L5917-L6053) |
| 上傳誰持有／何時淘汰 | GPU texture 在 platform sprite atlas，生命週期由 gpui 管理；window 有 **64 MiB inactive image atlas** 上限；可用 `App/Window::drop_image` 主動丟；**沒有公開的 VRAM 用量或 adapter texture 上限查詢** | [`MAX_INACTIVE_IMAGE_ATLAS_BYTES`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L1228)、[`drop_image`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6055-L6064) |
| sRGB／濾鏡 | atlas texture 是 non-sRGB `Bgra8Unorm`/`Rgba8Unorm`，sampler 固定 **linear**、無 mipmap；圖片位元組不經 gamma 轉換；**不能選 nearest** | [atlas 格式](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L441-L459)、[sampler](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L1198-L1205)、[poly shader](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/shaders.wgsl#L1449-L1464) |
| 裁切／翻轉／旋轉／z-order | `paint_image` 可用 `bounds`∩`image_bounds` 做子區裁切；image sprite **沒有變換矩陣**（旋轉必須留在 CPU 管線）；z-order 就是 paint 順序 | [`paint_image`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L5917-L6005)、[`PolychromeSprite`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/scene.rs#L1150-L1159) |
| 畫布互動 | 自訂 `Element`／`canvas` + `insert_hitbox` + `on_mouse_event` + `capture_pointer` 可完整承接 Fit/Actual/zoom/pan、crop overlay；pinch 只有 Wayland backend 會送 | [`capture_pointer`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L4134-L4146)、[`insert_hitbox`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6284)、Wayland pinch [client.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/client.rs#L2773) |
| 重繪／靜止 | demand-driven：`cx.notify()`／`window.refresh()`／`on_next_frame` 才畫；閒置不畫。**X11** 可見視窗有週期性 refresh timer（只喚醒、無 dirty 不畫）；**Wayland** 完全 demand-driven | [frame loop](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L2260-L2360)、[X11 timer](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/x11/client.rs#L2058-L2102)、[Wayland frame loop](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/window.rs#L1025-L1080) |
| 背景 worker 喚醒 UI | UI 單 thread；worker 只能送 channel；由 UI 端的 foreground task（`cx.spawn`）await 後 update + `cx.notify()`；`SendForegroundExecutor` 只接受 `Send` future，不能直接持有 `AsyncApp`/`Entity` | [executor.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/executor.rs#L37-L47)、[App::spawn](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app.rs#L2704-L2720)、[AsyncApp](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app/async_context.rs#L16-L27) |
| 截圖 | 真實視窗**沒有**截圖 API；只有 `test-support` 的 `HeadlessAppContext`／`Window::render_to_image`（Linux wgpu headless）；Wayland 的 `screen-capture` 未實作 | [`render_to_image`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3554-L3558)、[headless](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app/headless_app_context.rs#L177-L181)、[Wayland screen capture](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/client.rs#L1296-L1308) |
| 後端 | Linux：`gpui_renderer_wgpu`（wgpu 31.0.1，Vulkan｜GL）；Windows：D3D11；macOS：Metal。v0.3.0 沒有 blade。Linux 取代 egui-wgpu（wgpu 30）的 UI renderer；Windows 則不再是 wgpu | [wgpu instance](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L492-L500)、[Windows d3d11](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_windows/Cargo.toml) |
| lavapipe／WSLg | Linux adapter 允許 CPU adapter（`reject_software=false`）；本機現行 app log 顯示 wgpu 用 llvmpipe Vulkan、`texture_limit=8192`；本票 headless probe 也實測選到 llvmpipe Vulkan。gpui 在 WSLg 的實際開窗本票未驗證 | [adapter 選擇](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L139-L150)；本機 log |
| 對 v1.2 的影響 | **CPU 像素不能省**：要畫圖就必須保留 `Arc<RenderImage>`；因此顯示中的 render 同時佔 CPU（RenderImage）與 VRAM（atlas）。VRAM 上限要改由 app 自己的帳本控制；adapter 上限查不到會影響 tile 觸發；每幀 16 MB 上傳要由 app 控制新 `RenderImage` 的數量；棋盤格沒有內建 pattern，別用每格 quad 繪製 | 見 §4、§8 |

---

## 1. 版本、來源與本機事實

### 1.1 版本 pin

- crates.io：`gpui` 最新版 **0.3.0**，發佈於 **2026-12-09T17:39:16Z**；[crates.io/crates/gpui](https://crates.io/crates/gpui)。`gpui_platform`、`gpui_renderer_wgpu` 等也是 0.3.0。
- git：tag `v0.3.0` 指向 `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`（2026-12-09，"Prepare v0.3.0 release"）。本註的所有 gpui 行號與行為都以這個 tag 為準。
- 官方定位：pre-1.0、**沒有 MSRV**、追蹤最新 stable Rust（[README](https://github.com/zed-industries/gpui/blob/v0.3.0/README.md)）；edition 2024。本機 `rustc 1.100.1`；本票的 probe 已用 gpui 0.3.0 完成 debug 編譯與執行（§6.4）。
- 依賴：`wgpu = "=...31.0.1"`（Linux 啟用 `vulkan`、`gles`、`webgpu`、`metal` features，見 [gpui_renderer_wgpu/Cargo.toml](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/Cargo.toml)）、`image 0.25.10`、`smallvec`。本專案目前也依賴 `image 0.25.10`，可直接共用同一個 `image` 版本；目前是 `wgpu 30.0.2`、`egui 0.38`。

### 1.2 本機事實（不是 gpui 的承諾）

- `scripts/env-probe.sh`：Ubuntu 26.04.1／WSL2、`DISPLAY=:0`、`WAYLAND_DISPLAY=wayland-0`、`/dev/dri` 不存在、`rustc 1.100.1`；pkg-config 有 `fontconfig`、`wayland-client`、`xkbcommon`、`x11`、`xcb`；有 `libvulkan.so.1`。官方 Linux 需求列了這些系統套件（[docs/src/platforms/linux.md](https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/platforms/linux.md)）。
- 既有 image-viewer 的執行 log 連續出現兩個 adapter：`llvmpipe (LLVM 22.1.2, 256 bits)` 的 **Vulkan** 與 **Gl** version；選中的是 **Vulkan**，`wgpu_backend=Vulkan texture_limit=8192`，並有 `Software rasterizer detected` 警告。這是目前 eframe/egui-wgpu（wgpu 30）的量測；gpui 用 wgpu 31，但在同一 Vulkan ICD 上預期仍是 llvmpipe、同一 `max_texture_dimension_2d=8192`（推測，未由 gpui 確認）。

### 1.3 本票實際跑了什麼

1. 讀 gpui `v0.3.0` 原始碼（clone 在 `.worktrees/_scratch/wayfinder/gpui-rendering/gpui-src`）、官方文件與本專案 spec/程式碼。
2. 量測本機環境與現有 app 的 wgpu adapter log。
3. **成功編譯並執行** scratch 的 headless probe（`.worktrees/_scratch/wayfinder/gpui-rendering/gpui-probe`）：用 `HeadlessAppContext` 畫 64×64、600×400、2×2 放大、半透明與全透明 `RenderImage` 並截圖、抽樣像素（結果見 §6.4）。
4. **沒有**跑真實的 gpui 視窗、沒有跑 `cargo shot` 的 gpui 版本、沒有修改產品程式碼。

---

## 2. 影像呈現：哪些 API 能做什麼

### 2.1 進入點與適用範圍

| API | 能做什麼 | 限制／本票判斷 |
| --- | --- | --- |
| `img(source)`（`ImageSource::Resource`） | 由 gpui 自己用 `image` crate 解檔（含 EXIF orientation 套用、GIF/WebP 動畫、SVG via resvg），有 loading/fallback、aspect ratio、`object_fit`、`grayscale` | 不是本專案的 Decoder：沒有 AVIF/JXL/PSD/多頁 TIFF/PDF/RAW，且 gpui 的本地檔案上限 128 MiB（遠端 32 MiB）；**本專案應走 `Render`**。見 [img.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/img.rs#L40-L63) |
| `ImageSource::Render(Arc<RenderImage>)` | 把我們已經解好、縮好、轉好的 RGBA8 → `RenderImage`（實際 bytes 要 BGRA）交給 gpui | **對接 v1.2 Engine 的正確入口**；`img` 會依圖片尺寸設 layout，或由我們用 `canvas` 直接 `paint_image` |
| `ImageSource::Image(Arc<Image>)` | 原始的「壓縮檔案 bytes + format」再由 gpui 解碼 | 與 `Resource` 相同的解碼限制；不適合 |
| `ImageSource::Custom(closure)` | 每次 layout/paint 呼叫 closure，回 `Option<Result<Arc<RenderImage>>>`；可在資料未到時回 `None` | 沒有內建 cache；closure 在 layout 與 paint 都可能被呼叫，呼叫端要保證同一個內容回同一個 `Arc`（identity 決定 atlas key） |
| `canvas(prepaint, paint)` | 低階 paint callback，拿得到 `Bounds<Pixels>`、`&mut Window`、`&mut App`；可呼叫 `window.paint_image`、`paint_quad`、`paint_path`、`paint_glyph`、`paint_svg` 等 | 沒有 hitbox；要互動需另外 `window.insert_hitbox`＋`on_mouse_event`，或包在會互動的 `div` 裡 |
| 自訂 `Element` | 完整 request_layout/prepaint/paint 流程、可保存 element state、回傳 hitbox；能做上面所有事 | 最多控制權，也最多樣板；本專案畫布很適合 |
| `Window::paint_image` | 畫一張 `Arc<RenderImage>` 的某一 frame，可指定 `bounds`/`image_bounds`/corner radii/grayscale | 只接受 `RenderImage`；不暴露 texture handle；見 §2.3 |

官方 `img` 的 paint 路徑是 `source.use_data(...)` 後呼叫 `window.paint_image(...)`（[img.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/img.rs#L486-L520)）。本專案如果用 `img`，只是包了一層光柵圖片的 layout；用 `canvas`＋`paint_image` 可完全控制貼圖位置與可見範圍。

### 2.2 上傳、身分與更新

- `RenderImage` 是**純 CPU 資料**：`id: ImageId`（`RenderImage::new` 用 global atomic 遞增）＋一個或多個 `image::Frame`（BGRA bytes）。建構子 `RenderImage::new(impl Into<SmallVec<[Frame; 1]>>)` 是公開的；`ImageId` 每次 new 都是新的（[assets.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/assets.rs#L43-L70)）。
- **真正上傳發生在 paint**：`Window::paint_image` 以 `AtlasKey::Image(RenderImageParams { image_id, frame_index })` 去 `sprite_atlas.get_or_insert_with`；第一次畫時把 CPU bytes 放進 atlas，之後重用（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L5917-L5968)）。`get_or_insert_with` 的語意與 `PlatformAtlas` trait 見 [platform.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/platform.rs#L1920-L1941)。
- **Image cache 與本路線無關**：gpui 的 `ImageCache` trait／`RetainAllImageCache`／`img().image_cache(...)`／`image_cache(...)` element 是為 `ImageSource::Resource` 與 `Image` 的「編碼檔 → 解碼」結果做快取；`clear`/`remove`/釋放時會呼叫 `cx.drop_image` 把 GPU 端也丟掉（[image_cache.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/image_cache.rs#L190-L295)、[img.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/img.rs#L540-L568)）。沒指定 cache 的 `Resource`/`Image` 走 window 的 asset cache（`use_asset`）。`Render` 與 `Custom` **不經過** image cache；v1.2 的 display render/tile/thumbnail 生命週期應由本專案自己的表與 LRU 管理，gpui 的 cache 不參與。
- **沒有原地更新 texture 的 API**：`RenderImage` 的 frame bytes 在建構後不變；同一 `ImageId` 不會重新上傳新內容。想在 zoom 後換成新的 render，就是產生**新的 `RenderImage`（新 id）**，舊的丟掉（或 `drop_image`）。同理，tile 更新＝新 id；沒有 partial texture update。
- **淘汰**：呼叫端丟掉最後一個 `Arc<RenderImage>` 後，gpui 會在下一個 effect cycle reap；主動丟可用 `App::drop_image`/`Window::drop_image`。`drop_image` 對目前已畫或下一幀要畫的 frame 只會標記 `evict_when_inactive`，其餘立即從 atlas 移除（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L1290-L1312)、[`drop_image`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6055-L6064)）。
- 只要 UI 還要在下一幀畫這張圖，就**必須**保留 `Arc<RenderImage>`（沒有只留 GPU texture 而不留 CPU bytes 的公開路徑）。這是 §4 與 §8 的核心。

### 2.3 顏色、透明度與濾鏡（sRGB 的實際行為）

- 解碼路徑確認：gpui 把 RGBA8 的 bytes **只做 R/B 對調**後存成 `Frame`（[platform.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/platform.rs#L3603-L3618)）；`RenderImage` 的文件註明是 BGRA 格式；decode 路徑沒有 premultiply，所以是 straight alpha。本專案的 pixels 是 RGBA；走 `RenderImage` 時要自己 swap R/B（用 `image::RgbaImage::from_raw` 包住，bytes 實為 BGRA）——或直接保留一個 BGRA staging buffer。
- atlas texture 格式是 `Bgra8Unorm`／`Rgba8Unorm`（**不是 sRGB view**），mip level 固定 1（[wgpu_atlas.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L441-L459)）。wgpu surface 也優先選 `Bgra8Unorm`／`Rgba8Unorm`（[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L398-L419)）。也就是說：
  - **圖片位元組不被當成 sRGB 做硬體解碼**；shader 的 poly-sprite 路徑直接 `textureSample`、套 opacity/grayscale/corner AA 後輸出（[shaders.wgsl](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/shaders.wgsl#L1449-L1464)），沒有線性化或 sRGB 轉換。這是「pass-through、假設 sRGB」；**沒有 ICC、每影像 color space、HDR 或 gamma 選項**。
  - 混合在儲存空間進行（surface 通常也是非 sRGB UNORM；alpha blend state 依 surface alpha mode 選 `ALPHA_BLENDING` 或 `PREMULTIPLIED_ALPHA_BLENDING`，shader 用 `blend_color` 乘 opacity；[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L776-L788)、[shaders.wgsl](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/shaders.wgsl#L388-L393)）。v1 只假設 sRGB，語意上可接受，但和 egui 的顏色處理是否有差異，本票沒有做像素比對。
  - surface 的 alpha mode 是 PreMultiplied 時，shader 會把 RGB 乘上 alpha；透明區讓後面畫的東西（棋盤格）透出來，**前提是我們有先畫背景**。
- **濾鏡固定 linear**：wgpu 的 sampler min/mag 都是 `FilterMode::Linear`（[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L1198-L1205)），沒有 nearest 選項，`img` 與 `paint_image` 也都沒有 filter 參數；沒有 mipmap。
  - 注意：v1 §3.4 的「>100% 用 nearest」在現行架構主要是 **CPU 取樣**（tile_pixels 的 `nearest = scale >= 1.0`，見 `src/app/engine.rs:1363`），顯示 texture 的 GPU 端正常是 1:1。因此在 gpui 上，只要 View render 的 target 與實際顯示的裝置像素一致（fit 也是 target=viewport），linear sampler 不會改變 nearest 的結果；但**一旦幾何不是 1:1**（tile 邊緣取整、fractional DPI、target 被 16 MB 上傳上限截成 tile、fractional scale、縮放中的舊 texture），gpui 只會線性過濾、無法回退 nearest。這點要列入 prototype 的檢查（tile 接縫、放大銳利度），不能用「egui 有 NEAREST 所以 gpui 也該有」推測。

### 2.4 裁切、翻轉、旋轉與 z-order

- **裁切／平移**：`paint_image(bounds, image_bounds, ...)` 的可見區是 `bounds.intersect(image_bounds)`；若只看得到一部分，它會依比例從 atlas tile 取 sub-rect 再畫（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L5917-L6005)）。這對「影像大於 viewport、只畫可見範圍」足夠；但它是**單一 RenderImage 內部的比例裁切**，不是任意 source rect 的通用 API。tile 化仍由我們自己完成。
- **旋轉／翻轉**：`PolychromeSprite`（圖片）沒有 `transformation` 欄位，只有 bounds、content_mask、corner radii、grayscale、opacity（[scene.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/scene.rs#L1150-L1159)）；有 `TransformationMatrix` 的是 monochrome sprite（字形/SVG 等，[scene.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/scene.rs#L1063-L1075)）。這不阻礙本專案：Orientation 與 Edit（旋轉／crop）本來就折在 CPU 的 `display_transform`／tile 像素生成（`src/render/mod.rs`），GPU 端只需要畫 upright、軸對齊的 tile。**不要把「GPU 旋轉影像」當成 gpui 的能力。**
- **z-order**：沒有 z-index 欄位；Scene 依 paint 順序收集 primitive，`finish()` 以 bounds tree 給的 `order` 排序（[scene.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/scene.rs#L306-L332)）。所以 crop overlay（dim、邊框、把手）只要在影像之後、同一 paint callback 或後面的 element 畫，就會蓋在上面；要跨 element 延後可用 `deferred(child)`／priority（[deferred.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/deferred.rs#L7-L95)）。`window.paint_layer` 可畫一層 scene（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L5346-L5353)）。本專案的 overlay 不需要 z-buffer 或排序 API，但**每個 overlay 元素都是獨立的 scene primitive**，數量要控制。
- **corner radius／裁切形狀**：`paint_image` 接受 `Corners`，可在 sprite 上做圓角 AA；content mask 也可裁切。棋盤格本身**沒有內建**，見 §4.4。

---

## 3. 畫布互動

### 3.1 座標與 DPI

- gpui 的尺寸與事件座標都是 `Pixels`（邏輯像素）；`window.viewport_size()`、`window.bounds()`、`Window::scale_factor()` 提供 layout 與 DPI（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3618-L3625)、[`scale_factor`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3818)）。`paint_image` 內部把 `Pixels` 換成 `ScaledPixels`/`DevicePixels` 並 snap（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6007-L6028)）。
- 現行 `viewer.rs` 的 `ppp` 在 gpui 是 `window.scale_factor()`：`image_screen_rect` 的 `display.w * zoom / ppp` 對應 gpui 的 `display.w * zoom / scale_factor`（見 `src/app/viewer.rs:1213-1256`）。「Actual Size＝1 影像 px＝1 裝置 px」可維持：target 以裝置 px 計算，顯示 bounds 以邏輯 px 呈現且乘上 scale_factor 後等於 target。
- **要重新確認的點**：目前 `target` 用 `display × zoom` 計算，Fit 用 `viewport * ppp`（`src/app/viewer.rs:1213-1221`）。gpui 的 viewport 是邏輯 px，計算 Fit target 要乘 `scale_factor()`；crop overlay 的 `to_image` 映射則全程用邏輯 px（不需除 ppp），才不會與輸入座標不一致。

### 3.2 命中測試與滑鼠捕獲

- 每個 frame 的 hitbox 存在 `rendered_frame`，事件用「上一個畫出的 frame」做 hit test；要保住不變量，互動 element 必須每一幀都畫。`Window::insert_hitbox(bounds, behavior) -> Hitbox` 可在 paint 時插入（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6284)）；`Hitbox::is_hovered(window)` 依 mouse hit test（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L861-L875)）。
- 事件註冊：`Window::on_mouse_event::<MouseMoveEvent>(|event, phase, window, cx| ...)` 一次只活到下一個 frame（要在 paint 時再註冊）；capture phase 由前到後、bubble 由後到前，可用 `cx.stop_propagation()`（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6443-L6490)、dispatch [window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L6952-L6990)）。高階 `div` 有 `.on_mouse_down`、`.on_mouse_move`、`.on_click`、`.capture_any_mouse_down`、`.on_scroll`、`.on_pinch`、`.on_drag`（[div.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/div.rs#L125-L445)）。
- **滑鼠捕獲**：`Window::capture_pointer(hitbox_id)` 後，所有 mouse move/up 都路由到「`is_hovered` 為 true 的該 hitbox」聽眾，即使指標離開 bounds；mouse up 自動釋放（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L4124-L4146)、auto-release [window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L7001-L7004)）。但高階 `div().on_mouse_down(...)` 的 closure 拿不到 `HitboxId`；要拿捕獲 id，用**自訂 Element 的 prepaint 回傳 Hitbox，或 `canvas` 裡 `window.insert_hitbox`**（再把 id 存進 view state，在 down handler 裡 `window.capture_pointer(id)`）。`on_drag`/drag system 是另一條路，但它會建立 draggable payload 與拖曳預覽，不適合單純 pan；它也能把事件帶到窗外。
- **滾輪／縮放**：`ScrollEvent { position, delta, modifiers, touch_phase, source }`；delta 有 `Pixels`（精確）和 `Lines`（滾輪格）兩種（[interactive.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/interactive.rs#L522-L555)）。Wayland 的連續滾動送 Pixels、離散滾輪送 Lines（[client.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/client.rs#L2725-L2750)）；縮放倍率換算要自己寫（現行 egui 用 `1.1^(scroll/40)`）。`on_scroll` 只在 hitbox `should_handle_scroll` 時 bubble；`on_pinch` 是另一個事件。
- **pinch**：`PinchEvent { position, delta, modifiers, phase }`（[interactive.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/interactive.rs#L592-L620)）。Wayland backend 用 `zwp_pointer_gesture_pinch_v1` 發送（[client.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/client.rs#L2773-L2835)）；X11 backend 沒有 pinch emitter。WSLg 的 Weston 是否提供這個 protocol 未驗證；現行 egui 的 pinching 是否在 WSLg 可用也要一併確認，不能假設 parity。
- **雙擊**：`MouseDownEvent.click_count`（[interactive.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/interactive.rs#L148-L172)）或 `ClickEvent::Mouse(MouseClickEvent{down,up})`（[interactive.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/interactive.rs#L218-L228)）；可以偵測双擊，但是否也要處理 `on_click` 的「拖曳後不放 click」語意要測。
- **游標**：`window.set_cursor_style(CursorStyle::OpenHand, &hitbox)`／`set_window_cursor_style` 在 paint 時設定（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L4936-L4952)）；CursorStyle 有 `OpenHand`/`ClosedHand`（[platform.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/platform.rs#L3244-L3330)）。

### 3.3 crop overlay 與手勢

- crop overlay 是純 CPU 幾何：`to_screen`／`to_image` 映射照舊，拖曳八個把手與 `Move`/`New` 的 hit test 可在 canvas 的 paint closure 用 `MouseDownEvent.position`、`MouseMoveEvent.position` 自己算，或在每個把手插入獨立 hitbox。拖曳時對 canvas hitbox 呼叫 `capture_pointer`，避免滑鼠滑出把手就中斷。dim、邊框、把手都是 `paint_quad`/`paint_path`，在圖片之後畫即可（z-order 見 §2.4）。
- **Fit／Actual Size／5–1600% 縮放／平移** 是 UI 自身狀態，gpui 只提供 bounds、事件與時間；`clamp_pan`、`zoom_at_anchor` 等數值邏輯（`src/app/viewer.rs:1243-1256, 1676-1705`）可以幾乎照搬成以 `Pixels` 計算。拖曳平移建議用「primary 或 middle 按下 → capture_pointer → mouse move 累積 delta → 放開」；不要依賴 `.on_mouse_move` 只在 hover 才觸發。
- 現行 `response.dragged_by(Primary | Middle)`、`response.drag_delta()` 都是 egui 提供的狀態；gpui 沒有「drag threshold」helper，需要自己記「down position、是否超過門檻、按鍵」。這改動集中，不影響架構。

---

## 4. 預算、texture 歸屬與淘汰

### 4.1 GPU texture 由誰持有

- **GPU textures 全部在 platform 的 sprite atlas**，由 `gpui_renderer_wgpu` 建立，App/Window 不暴露 texture handle；`RenderImage` 只是 CPU 來源。`App/Window::drop_image` 是唯一的主動移除入口。
- **圖片大小的分界**：`is_dedicated_size` 以 `> 512`（device px）判斷；≤512² 的圖放進共用的 1024² atlas texture（`DEFAULT_ATLAS_SIZE`，etagere packing；同一 `is_image` 分類；每張 atlas 最多 16,384 個 packed tiles），>512 的圖則建立**自己大小的 dedicated texture**，兩邊都受 adapter `max_texture_dimension_2d` 限制（[wgpu_atlas.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L18-L27)、[allocate](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L393-L477)、[max packed](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L621-L633)）。這和 v1.2 的 **512² tile** 剛好對上：512² tile 會進共用 atlas、不會各自擁有 512² texture；fit/actual 的單張 display texture（通常 >512）會是 dedicated。
- 超大圖：allocator 對超過 max texture dimension 的 `RenderImage` 回 `None`，`paint_image` 回 `Err`（呼叫端 `.log_err()`）；gpui 不會替我們切 tile。**trigger tile 的 `max_texture` 仍須由本專案決定**。
- **adapter 上限不可從 gpui 查**：`Window::gpu_specs()` 回 `GpuSpecs { is_software_emulated, device_name, driver_name, driver_info }`，沒有 limits（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L7961-L7964)、[gpui.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/gpui.rs#L344-L358)）；`WgpuRenderer::max_texture_size()` 是 public，但 `Window` 拿不到 renderer（只能從自行建立的 renderer／platform 拿）。Linux 上 Wayland/X11 window 的 `gpu_specs` 會回傳 renderer 規格（[wayland/window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/window.rs#L2284-L2286)）；Windows 的實作回 `None`（文件註：Mac/Windows 是 None）；headless 的 TestWindow 本票實測也回 `None`。因此現行 `cc.wgpu_render_state.device.limits().max_texture_dimension_2d` 這條路在 gpui 要重做（自行建 wgpu instance 查 adapter、或要求 gpui 上游／fork 加 API、或改用固定保守值）。本機目前量的 llvmpipe Vulkan 上限是 **8192**。

### 4.2 淘汰、pin 與 `64 MiB` inactive 上限

- 每個 Window 有 `WindowImageAtlasCache`：記錄已畫的 `(image_id, frame_index)`、texture id、bytes、最後使用 frame。`MAX_INACTIVE_IMAGE_ATLAS_BYTES = 64 * 1024 * 1024`，**每個 window**；非公開常數，不能在執行期調（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L1228)）。
- 每幀 `finish_frame`：本幀有畫的 tile 保留；本幀沒畫的 tile，若 `evict_when_inactive`（多幀影像且總 bytes > 64 MiB）或 `RenderImage` 已 drop，就移除；接著若 inactive 總 bytes > 64 MiB，依最久未用淘汰到 ≤64 MiB（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L1314-L1400)）。**「active」等於本幀有被 paint**，不是「app 還持有 Arc」。
- 所以：
  - **可見 tile 自動 pinned**（每幀都畫），這符合預算；但 app 不能要求 gpui 保留 >64 MiB 的「已不在畫面上」的 GPU tile。若 UI 想要 256 MB LRU 全部留在 VRAM，必須每幀也把它們 paint（代價是 scene sprite 數與上傳/沒有上傳但繪製），或接受 gpui 的 64 MiB，在需要時重傳。**本專案 256 MB VRAM 政策與 gpui 的 64 MiB inactive 政策是兩套帳**，要決定誰是權威（建議 app 為準，gpui 的淘汰視為 cache miss／代價，不影響正確性）。
  - `RenderImage` 被 drop 或 `drop_image` 後 atlas 移除；ramp-up 上傳成本在下一次 paint。tile 每次都是新 `ImageId`，不能重用舊 texture。
- **CPU 帳**：atlas 只存 GPU 像素，`RenderImage` 保留 CPU 像素。要畫的圖必須保有一個 strong `Arc<RenderImage>`；所以「VRAM 中有 N MB 的 display render」時，CPU 也有 N MB 的同一份像素（除非日後有 API 把 CPU 釋放；v0.3.0 沒有）。這不是重複計兩份不同來源，但 v1.2 的 CPU／VRAM 兩本帳不能假設「顯示 texture 已經不在 CPU」。從 Engine 的 `Vec<u8>` 移到 `image::RgbaImage`（R/B swap in place）可以避免再複製一份；tile 的 CPU bytes 需要保留到不再畫為止。這個決定了 §8 的 gate 怎麼算。

### 4.3 「只畫可見 tile」與 16 MB 上傳預算

- gpui 在 paint 時上傳；沒有「預先上傳但不畫」的 API。且 `paint_image` 開頭若 `bounds ∩ image_bounds` 為空就直接 return，**完全在畫面外的 tile 即使呼叫 `paint_image` 也不會上傳**（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L5927-L5937)）。因此：
  - 「只畫可見＋一圈」若那圈也要**上傳**，要用 `bounds=tile rect`（非空）讓它進 atlas，再由 content mask／clip 的 viewport 讓 GPU 裁掉；或接受一圈等真正進入畫面才上傳（第一次 pan 可能閃一格）。現行 `paint_image` 的 `bounds` 同時決定可見裁切；兩種策略要在 prototype 決定。
  - 「一幀最多 16 MB 上傳」：gpui 沒有每幀上傳預算；同一幀 paint 的**新** `RenderImage` 會一起上傳。UI 必須自己限制每幀新引入的 tile/RenderImage bytes（例如先放 N 張，剩下的下一幀再放），否則 16 MB 的 v1.2 約定只存在於 app 帳本、不在 gpui。
  - 「只畫可見透明區」的棋盤格（§4.4）也受限於同一件事：scene primitive 數量／上傳 bytes 由 app 控制。
- 小提醒：tile 的 512² 在 gpui 是「≤512」的 packed 類，所以 4 張 tile 可能共用一張 1024² atlas；discard 單張 tile 時 etagere 只是 deallocate 子區塊，**整張 atlas texture 不會因此縮小或釋放**，直到 atlas 內沒有 live key 才會 free（[wgpu_atlas.rs remove](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_atlas.rs#L349-L382)）。所以 256 MB VRAM 帳本要考慮 atlas 的實際容量（atlas texture 的 `texture_bytes`），而非只是 sum(tile bytes)。這個值沒有公開 API 可查（`PlatformAtlas::texture_bytes` 是 platform trait 方法，App 拿不到 atlas）。

### 4.4 棋盤格

- gpui 沒有棋盤格 pattern、沒有自訂 shader API（v0.3.0 的 paint API 只到 `paint_image`/`paint_quad`/`paint_path`/`paint_svg`/`paint_glyph` 等；沒有 user shader 註冊入口）。
- 可行做法與代價：
  1. **每格 `paint_quad`**：和現行 egui 一樣在可見影像區畫 16 px方格。簡單、只畫可見區，但 scene primitive 數與可見面積成正比（每 256 px² 一個 primitive），違背 v1.2 §3.8（不變量 24）「每幀繪製成本不得與 viewport 面積成正比」的精神；大圖會產生大量 instance data。
  2. **一張棋盤格 `RenderImage` 當背景 sprite**：依可見影像區尺寸產生（或預先產生大張）棋盤格紋理，一次 `paint_image`。成本 O(1) primitive，但要管理棋盤格 texture 的尺寸／縮放（16 px 若定義在螢幕空間，縮放和平移會改變其像素對齊）與 CPU／VRAM 額外記憶體；只有 `meta.format.has_alpha()` 時才畫（現行 `src/app/viewer.rs:2719-2728` 的條件）。
  3. **把棋盤格烘進 View render**：改 CPU 像素，會污染 Save As／crop 使用的像素路徑，且每次 zoom 都要重烘；不建議，除非介面契約另立。
  4. 上游加 shader：見 §9 路線 B；0.3.0 沒有。
- 本票沒有做棋盤格效能實測；這是 prototype 必須量的項目（v1.2 acceptance 的「每幀成本不隨 viewport 面積」）。

---

## 5. 重繪、frame scheduling 與 background 喚醒

### 5.1 demand-driven 的 frame loop

- 入口：
  - 狀態變更後 `cx.notify()`（`Context::notify`；有 observer 通知與 window invalidator），或在 paint／低階操作後 `Window::refresh()`（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3029-L3036)、[App::notify](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app.rs#L3442-L3470)）。
  - `Window::on_next_frame(callback)`：下一個 frame 前執行，會 schedule frame（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3369-L3376)）。
  - `Window::request_animation_frame()`：`on_next_frame` 的包裝，下一 frame 對 current view `notify`；**一次性**，所以連續動畫要每幀再呼叫（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3380-L3393)）；`with_animation` 的 scene animation 會自動要求 frame 並依 `max_fps`/steps 節流（[animation.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/animation.rs#L17-L105)、[Scene::animation_frame_interval](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/scene.rs#L104-L115)）。
  - 多幀 `RenderImage` 經由 `img` 元素：在 `request_layout` 自行推進 frame 並呼叫 `request_animation_frame`，只有 window active 且 `!cx.reduce_motion()` 時才做（[img.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/img.rs#L329-L400)）。本專案動畫是 Engine 逐幀 View render，不應用 gpui 的多幀 `img`；應自己驅動（每幀新 RenderImage + `request_animation_frame` 或 timer）。
- `platform_window.on_request_frame` 的 callback（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L2197-L2440)）：
  - 只有 `invalidator.is_dirty() || force_render` 才 `window.draw(cx)`；沒有 dirty 但有 `needs_present`（如動畫繼續、high-rate input）才只 present；否則不做任何 GPU work。frame 依 active/inactive、PowerMode、thermal state、animation interval 節流（[minimum_frame_interval](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L1663-L1685)）。
  - draw 後若仍有 dirty、next-frame callback 或 scene animation，會再 schedule；這使「動畫」能連續、而「靜止」不需要 timer。
- **閒置**：
  - **Wayland**：`frame_loop` 有 Parked/AwaitingCallback/Scheduled 等狀態；`schedule_frame()` 只在 Parked 時 ping，指標事件或 `notify` 才會排下一幀；present 後等下一個 compositor frame callback（[wayland/window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/window.rs#L1025-L1080)、[draw](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/window.rs#L2068-L2114)）。閒置時沒有 frame callback、沒有 timer，符合 `request_repaint_after` 不存在也不需要的模式。
  - **X11**：沒有 compositor frame callback，使用「可見視窗以螢幕刷新率週期性 timer」；`start_refresh_loop` 每 refresh 週期呼叫 `window.refresh(RequestFrameOptions{require_presentation:false,...})`，進到 gpui 的 frame callback 後**沒有 dirty 就不 draw**（[x11/client.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/x11/client.rs#L1977-L2102)）。所以「靜止不重繪」在 X11 也成立（不 draw/present），但不是「靜止不喚醒」；v1.2 的 idle CPU <1% 要在 X11 下另外量（WSLg 預設 Wayland；若退回 X11 才有此路徑）。
  - 其他潛在的 frame 需求：`img` 多幀動畫、`with_animation`、expected input `require_presentation`、high-rate input 的 VRR 保持。只要我們的 UI 沒有這些，就不會有連續 frame。
- **iOS/macOS 不在範圍**；App 的 `reduce_motion` 若被設為 true，gpui 的內建動畫會停止要求 frame（[animation.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/elements/animation.rs#L76-L105)），本專案的播放控制可另外忽略或遵循。

### 5.2 debounce、timer 與 Engine 的 wake 回呼

- gpui 沒有「N 毫秒後重繪」的 `request_repaint_after`；做法是 `cx.spawn(async move |cx| { cx.background_executor().timer(Duration::from_millis(100)).await; cx.update(...) })`，醒來更新 state + `cx.notify()`。前景 task 在 main thread poll，timer 到時 dispatcher 會喚醒 main loop。現行 `RESIZE_DEBOUNCE`/`RENDER_DEBOUNCE`/`STATE_DEBOUNCE`（`src/app/viewer.rs:31-43`）可照這個模式。
- 現行 Engine 的 wake 是 `app.engine.set_wake(move || ctx.request_repaint())`（`src/app/viewer.rs:396`）；gpui 沒有 thread-safe 的「request repaint」。可行方案：
  1. Engine 的 wake closure 改成 send 到某個 `async_channel`（或 `std::sync::mpsc` + 條件變數），UI 一個 foreground task 迴圈 `await` 它，收到後把結果寫入 view state 並 `cx.notify()`；channel 的 waker 會喚醒 foreground executor 的 dispatcher。**wake closure 本身不要碰 Window/App/Entity。**
  2. 如果 worker 只要「叫醒 UI 再來拿結果」，`BackgroundExecutor::spawn` 的 Task 在 UI 的 foreground task 中 `await`，完成時自動回到 main thread；不需要另外 wake。
  3. `ForegroundExecutor::to_send()` → `SendForegroundExecutor::spawn(Send future)` 可從 worker 把一個 `Send` future 送到 main thread（[executor.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/executor.rs#L37-L47)、[L316-L322](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/executor.rs#L316-L322)），但該 future 不能捕獲 `AsyncApp`/`Entity`/`Window`（`AsyncApp` 內含 `Weak<AppCell>` 與 `Rc`，不是 `Send`；見 [async_context.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app/async_context.rs#L16-L27)）。它適合完成一個 oneshot／把控制權交回 UI task，不適合直接操作畫面。
  - `cx.spawn`/`window.spawn`/`Context::spawn` 都在 main thread poll（[App::spawn](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app.rs#L2704-L2720)、[Context::spawn](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app/context.rs#L220-L237)）；背景工作要用 `cx.background_executor().spawn(...)`（[executor.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/executor.rs#L85-L130)）。
- **WSLg/其他平台的行為一致**：dispatcher 用 platform event loop 的 waker 叫醒；背景 task 完成或 foreground task 被 channel 喚醒時，沒有 `cx.notify` 就不會畫。這是 v1.2「靜止不重繪」可以依賴的機制。

---

## 6. 截圖與測試

### 6.1 真實視窗沒有截圖 API

- gpui v0.3.0 **沒有** window/viewport 的 screenshot API（原始碼中搜 `screenshot` 只在 headless／visual test 與 screen capture 功能出現；沒有 `Window::screenshot`）。`screen-capture` feature 是「擷取桌面/視窗來源」（`scap`），不是把自己這一幀畫出來的 scene 讀回；Linux Wayland 在啟用 `screen-capture` feature 時 `is_screen_capture_supported` 回 true，但 `screen_capture_sources` 回 `Err("Wayland screen capture not yet implemented.")`（[client.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/wayland/client.rs#L1289-L1310)）；X11 用 scap（[client.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/x11/client.rs#L1682-L1694)）。WSLg 預設 Wayland，這條路不可用。
- 現行 `cargo shot` 是把 app 內建 debug harness 用 egui 的 `ctx.request_screenshot` 讀回 viewport（`src/app/capture.rs:147-170`；frame 由 `capture.rs:127` 的 `request_repaint` 推進，`src/app/viewer.rs` 的 capture 呼叫）；這個能力在 gpui 沒有等價物。

### 6.2 可行的 headless 路徑（需要 feature）

- `HeadlessAppContext` 是 `test-support` feature 下的測試用 App（[app.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app.rs#L37-L75)、[headless_app_context.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app/headless_app_context.rs#L38-L188)）：
  - `HeadlessAppContext::with_platform(text_system, asset_source, || gpui_platform::current_headless_renderer())`；`open_window(size, build_root)`；`update_window`；`capture_screenshot(window)` 回 `RgbaImage`。
  - `capture_screenshot` 呼叫 `window.render_to_image()`，它只把 `rendered_frame.scene` 交給 platform 的 headless renderer，**不會** present 到視窗（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3554-L3558)）。Capture 前必須先 `window.draw(cx)` 產生 rendered frame；我 probe 的用法是在同一個 `update_window` closure 裡 `window.draw(cx)` 後 `window.render_to_image()`。
  - Linux 的 headless renderer 是 `gpui_renderer_wgpu::WgpuHeadlessRenderer`（wgpu Vulkan/GL、離屏 texture + readback；[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L2296-L2300)、[new_headless](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L188-L257)）；`gpui_platform::current_headless_renderer()` 只在 macOS 與 Linux 有實作，**Windows 回 `Ok(None)`**（[gpui_platform.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform/src/gpui_platform.rs#L108-L126)）。
  - headless renderer 的 feature gate：`test-support` 或 `bench-support`（[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L2272-L2300)）；`Window::render_to_image` 是 `test-support`。`HeadlessAppContext` 用 `TestDispatcher`，時間是虛擬的：`advance_clock`、`run_until_parked`，需要真實 I/O 時 `allow_parking`（[headless_app_context.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app/headless_app_context.rs#L117-L144)）；官方 testing.md 也說明這套 harness 的用法。
  - `VisualTestContext` 是 macOS-only（`#[cfg(all(target_os = "macos", ...))]`，[app.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/app.rs#L44-L45)），不是 Linux 的路。
- 結論：**免互動取得畫面在 WSLg 是可行的，但是走 headless renderer（不開視窗），不是從 WSLg 視窗截圖**；需要 gpui `test-support`（或 `bench-support` 的 `Window::rendered_scene()` + `PlatformHeadlessRenderer` 組合；`rendered_scene` 在 [window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L3560-L3565)，是 `bench-support` gate）。WSLg 的 lavapipe 能否建立 headless wgpu device 已由本票 probe 確認可以（§6.4）。

### 6.3 對 `cargo shot` 的影響

- 現在的 `cargo shot` 是 **debug-only、在 app 內**用 egui 截自己的 viewport；gpui 沒有等價 API，不能只是把 `ctx.request_screenshot` 換掉。
- 可選方案：
  1. **Headless capture 工具**（推薦；見 §6.2）：另外一支 dev/xtask 工具用 `HeadlessAppContext` + 同一個 view tree（把 UI 與 `Application` 啟動解耦，可能是 UI-agnostic view model 或能注入 `&mut Window`/`&mut App` 的 build function），載入 fixture、推進到圖片就緒後 `capture_screenshot` 存 PNG。優點：不依賴 WSLg 視窗、不依賴桌面截圖權限、可在 CI 跑。缺點：要 `test-support` feature（會把 `gpui` 的 test-support 依賴拉進 dev build；若和產品 build 同 workspace 會 feature-unify），且它**沒有驗證真正的 WSLg 視窗、WM、輸入或呈現**；現行 `cargo shot` 會經過真實視窗路徑；改用 headless 後這部分呈現不再被覆蓋，需另立 smoke/manual gate。
  2. **X11/Windows 螢幕擷取**：gpui 的 `screen-capture` feature 在 X11/Windows 可用；Wayland（WSLg 預設）不可用；而且那是截桌面，不是截 app 的 scene，會受遮擋與縮放影響。不適合當主要 `cargo shot`。
  3. **上游加 API／fork**：要求 gpui 提供 `Window::screenshot` 或讓 renderer readback scene；控制力最好，但要維護 patch（見 §9 路線 B）。
- 對 acceptance 的影響：`docs/acceptance-v1.2.md` 的 screenshot 項目需要區分「headless 輸出」與「真實視窗目視」；`cargo shot --view fit/actual/crop/settings` 等可以續用概念，但 harness 要重寫成 headless 驅動（包括等待 Engine 的非同步結果）。Windows 的 `scripts/win.sh shot` 是另一個 OS 層級工具，不受 gpui 的 API 影響（但若要用 gpui 的 `cargo shot` 在 Windows 跑，`current_headless_renderer` 回 None，會失敗）。

### 6.4 本機 probe（實際結果）

- 位置：`.worktrees/_scratch/wayfinder/gpui-rendering/gpui-probe`（scratch，未進 repo）。依賴 `gpui = "=0.3.0"`（`test-support`）、`gpui_platform = "=0.3.0"`（`test-support`、`wayland`、`x11`）、`gpui_renderer_wgpu = "=0.3.0"`（`test-support`）、`image 0.25`。
- 做的事：`HeadlessAppContext::with_platform(CosmicTextSystem, Arc<()>, || gpui_platform::current_headless_renderer())`，開 400×400 的 offscreen window；用 `canvas` 直接 `window.paint_image` 畫：
  - 64×64 四色象限圖（≤512 → packed atlas）；
  - 600×400 四色象限圖（>512 → dedicated texture）；
  - 2×2 紅／藍放大到 100×100（檢查 linear 濾鏡）；
  - 50% alpha 綠與全透明圖（檢查 alpha blending 與背景）；
  然後 `window.draw(cx)`→`window.render_to_image()` 取回 RgbaImage，抽樣像素。
- 結果（2026-12-15，實際跑完）：
  - **編譯／執行**：`cargo build` 成功；執行時 wgpu 先嘗試 GL（`EGL 'eglInitialize' code 0x3001: DRI2: failed to load driver`，無 `/dev/dri` 的預期結果），再選 **`llvmpipe (LLVM 22.1.2, 256 bits)` (Vulkan)**。因此 **gpui 0.3.0 的 headless wgpu 路徑在 WSLg 的 lavapipe 上可用**。
  - **輸出**：`HeadlessAppContext` 的 window 是 400×400 logical、`scale_factor=2`，capture 回 800×800 的 RGBA；`window.gpu_specs()` 在 TestWindow（headless）是 `None`（即使 renderer 已選到 adapter）。
  - **BGRA／atlas 路徑**：64×64 四色象限（≤512、packed）與 600×400 四色象限（>512、dedicated）抽樣都是正確的 R/G/B/白——`[255,0,0,255]`、`[0,255,0,255]`、`[0,0,255,255]`、`[255,255,255,255]`。這確認了 render-to-image 的 R/B 順序與兩種 atlas 尺寸路徑。
  - **濾鏡**：2×2 紅／藍放大到 100×100（logical）時，logical x=40..63 的取樣由 `[177,0,78]` 漸變到 `[60,0,195]`，是**線性放大**（nearest 會是硬邊）。gpui 沒有可切換的 sampler，這與原始碼一致。
  - **alpha**：50% alpha 綠疊在既有的藍色上得到 `[0,128,127,255]`，全透明像素顯示下層藍色；背景 `[32,32,32]`。透明度合成正常（straight alpha）。
  - 這個 probe 沒有測到：>max_texture_size 的失敗路徑、`drop_image`／64 MiB 淘汰、滑鼠互動、真實視窗。`WgpuHeadlessRenderer` 也沒有公開 `max_texture_size()`（`max_texture_size` 是 `WgpuRenderer` 的方法，不是 headless 型別），所以沒有從 gpui 直接量到 lavapipe 的 texture limit；8192 仍是從現行 app 的 wgpu 30 log 得知。
- 尚未做：真實 WSLg 視窗、真實滑鼠/滾輪/pinch、Windows D3D11、`cargo shot` 等價工具。

---

## 7. 後端與 lavapipe

| OS | gpui 0.3.0 renderer | 備註 |
| --- | --- | --- |
| Linux | `gpui_renderer_wgpu`（wgpu 31.0.1，`Backends::VULKAN \| GL`） | Linux platform 需要 `gpui_platform` 的 `wayland`/`x11` feature（非預設）；wgpu instance 固定 Vulkan／GL（[wgpu_context.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L492-L500)）；沒有 blade |
| Windows | `gpui_renderer_d3d11`（D3D11） | `gpui_platform_windows` 預設 features `["gpui/default","d3d11"]`（[Cargo.toml](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_windows/Cargo.toml)）；Windows 不再用 wgpu |
| macOS | Metal（platform Apple；不在本專案承諾） | `gpui_platform` 預設路徑 |
| Web | WebGL/wgpu web（不在範圍） | `gpui_platform_web` |

- **Linux 選 display server**：Wayland 優先（`WAYLAND_DISPLAY` 非空），其次 X11（`DISPLAY`），兩者都沒有才 headless（[display_connection.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux/display_connection.rs#L24-L48)、[linux.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux.rs#L36-L46)）。WSLg 目前兩個變數都有，會選 Wayland。選錯（例如 Wayland socket 在但連不上）**不會**自動退回 X11。
- **adapter 選擇**：`WgpuContext::new` 允許 software（`reject_software=false`），排序是 discrete > integrated > other > virtual > cpu；若只有 software adapter 可用，仍會被選中（[wgpu_context.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L529-L580)、[排序](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L607-L655)）。只有在 **GPU device lost 後重建 context** 時會呼叫 `new_rejecting_software`（[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L2210-L2245)）；在 WSLg 若 device lost，這條會刻意排除 llvmpipe 並可能一直失敗。headless 路徑也接受 CPU adapter（[create_headless](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L210-L257)）。
- **lavapipe 支援**：Linux wgpu 有 Vulkan backend，adapter 不清除 CPU，本機現行 app 已用 llvmpipe Vulkan（§1.2）；gpui 的 `Window::gpu_specs()` 在 Linux 可讀到 `is_software_emulated`（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L7961-L7964)、[wgpu_renderer.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_renderer.rs#L1076-L1084)）。WSLg 的實際 window surface（Wayland + Vulkan lavapipe）尚未由本票驗證；「adapter 可用」不等於「Wayland surface config 一定成功」，但 adapter selection 會實際 configure surface 測試（[select_adapter_and_device](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L522-L600)）。
- **取代現有 eframe 的 wgpu？** Linux 上 gpui 自帶 wgpu 31，取代 egui-wgpu（wgpu 30）與 `CreationContext::wgpu_render_state`；UI 不再能拿到 `wgpu::Device` 或自建 texture。Windows 上 gpui 改成 D3D11（不是 wgpu），所以「v1 的 wgpu 後端限制」在 Windows 測試建置的意義會不同；macOS 未承諾。
- **Windows 測試建置**：`scripts/env-probe.sh` 的 toolchain 有 `x86_64-w64-mingw32-gcc`、stripper；`gpui_platform_windows` 依賴 `windows` crate 與 D3D11 renderer（以及 `windows-manifest` 的 build script）。本票未跑 `cargo xtask windows`；map 只要求測試建置，這需要另一張 prototype/建置票確認 mingw 交叉編譯是否可行。

---

## 8. 對 v1.2 預算與「靜止不重繪」的具體影響

### 8.1 CPU 512 MB／process

- UI 要畫的 display render／tile 必須保留 CPU `RenderImage`；這些 bytes 和 v1.2 已列的「目前＋上一個 View render、Prepared neighbour、Actual Size 全解析度 buffer」會重疊或共用。
- 建議把 Engine 的 display `Vec<u8>` 直接轉成 `RenderImage`（`image::RgbaImage::from_raw` 前先就地 swap R/B），不複製第二份；Engine 釋放原本的 buffer 所有權。tile 亦然。每個仍被 UI 持有的 `RenderImage` 都要在 v1.2 的 CPU 帳本中列帳，**即使同時在 GPU atlas 中**。
- 淘汰時要同時 drop `Arc`（或 `App::drop_image`）；只從 UI 的「看得見」清單移除但不 drop `Arc` 不會釋放 VRAM。

### 8.2 VRAM 256 MB／process

- gpui 沒有公開的現在用量；app 要用自己的來源 bytes 作帳（保守估值），並考慮：
  - ≤512² tile 進共用 1024² atlas，atlas 內未使用空間與整個 texture 不會因 tile 淘汰而立刻縮小（§4.1、§4.3 的 `remove`）；VRAM 可能高於 sum(tile bytes)。
  - display texture >512 是 dedicated，大小等於 texture 尺寸；被 evict 後要重傳。
  - gpui 自己可能把非 active 的 atlas tile 在 64 MiB×window 以上淘汰；app 的 256 MB LRU 若想要保留更多 tile，得持續畫或接受重傳。
  - 若要精確量測，需要在 gpui 上游加 API（例如 expose `texture_bytes`／平台渲染器的 atlas 統計）或 fork；v0.3.0 的 `Window::debug_state` 不含 VRAM（[window.rs](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/src/window.rs#L2894-L2950)）。
- **adapter 上限**影響 Tile 路徑的觸發條件；在拿到上限前，v1.2「超過 adapter max 才切 tile」的條件在 gpui 上不能用同樣的查詢實作。這是決策票要選的：固定保守上限（例如 8192，本機量測）、自行 query wgpu adapter、或 patch gpui。Windows D3D11 的上限更不能從 gpui 取得。

### 8.3 16 MB／frame 上傳與可見性

- gpui 不會限制每幀上傳；app 要限制這幀新 paint 的 `RenderImage` bytes（例如 tile 佇列每幀最多 16 MB；可見 display texture 一次上傳可能 >16 MB，需保持現行「>16 MB 就切 tile」的規則，或在 gpui 上以更容易的方式分塊）。
- 只畫可見＋一圈：fully offscreen tile 的 `paint_image` 不會上傳（§4.3），prefetch 得用 content-mask 技巧；這個行為要寫成 prototype 檢查與測試（tile 快取命中、上傳次數）。
- 每個 `RenderImage` 都要一個新 id 且不能更新；重複 zoom 或重新解碼會累積 atlas 項目直到 drop；養成「換 display 就立即 drop 舊 RenderImage」的紀律，否則 VRAM 帳會膨脹。

### 8.4 靜止不重繪

- gpui 的 demand-driven loop 讓「靜止不畫」自然成立（Wayland；X11 只喚醒不畫，見 §5.1）。但要確保：
  - 不用 gpui 的多幀 `img`（否則它自己持續 `request_animation_frame`）；動畫只在播放狀態驅動。
  - 沒有殘留的 timer（debounce/retry/status TTL）在 idle 持續 `cx.notify`；`last_activity` 等要檢查。gpui 的 text input/caret 是否在 focus 時排 frame、何時停，本票未查。
  - Engine 的 wake 不能無意義地叫醒 UI；每次叫醒若 `cx.notify` 就多一幀。
  - `with_animation` 只在真的需要動畫時用；`reduce_motion` 會自動停。
  - X11 的週期 refresh timer 仍在，idle CPU 要分 Wayland/X11 量；`v1.2` 的 <1% idle 門檻建議在 WSLg 的 Wayland 與 X11 各跑一次（若是只在 X11 fallback 才有）。
- 「每幀成本不隨 viewport 面積」：gpui 本身的 scene 生成與 GPU 像素成本仍是 O(可見面積)，不變；但**不要**用每格 quad 的棋盤格（§4.4），並控制 overlay primitive 數；grid 若要用 large texture 背景，要算上 CPU/VRAM。

### 8.5 其他 v1.2 項目

- Orientation／Edit 折在 CPU mapping 不變；`PolychromeSprite` 無旋轉不影響。
- 縮圖：`Thumbnail` 也是 `RenderImage`，會進同一個 atlas 與同一套 64 MiB inactive 規則；v1.2 的 256 MB VRAM 要把縮圖算進去（新模型與 egui 相同，但 gpui 的緩衝區行為不同）。
- 動畫：每幀一個 View render → 新 RenderImage、frame_count=1；舊格 drop；frame pacing 用 `request_animation_frame` 或 timer；`img` 多幀不要用。
- 錯誤／取消：Engine 的 Generation／Cancel 檢查不變；UI 收到過期結果要丟棄（不要建立 RenderImage）；gpui 的 event loop 只負責排 frame。

---

## 9. 整合路線與風險

### 路線 A（推薦）：gpui 原生 `RenderImage` + `canvas` 低階繪製

**做法**：保留 Engine/Decoder/ImageSource/View render 契約；UI 改成 gpui `Entity<View>` + `Render`。每個 display View render 或 tile 的 RGBA8 pixels 變成 `Arc<RenderImage>`（BGRA、必要時就地 swap），由 UI 持有並在每次 render 中用 `canvas`／`paint_image` 畫；可見 tile 由 app 的 tile 表與 `visible_tile_keys` 決定，unpainted offscreen tile 不上傳；crop overlay 用 `paint_quad`/`paint_path` 在同一 canvas 後面畫；互動用自訂 Element／canvas 的 `insert_hitbox` + `on_mouse_event` + `capture_pointer`；背景 Engine wake 改成 channel + foreground task；`cargo shot` 改成 headless `HeadlessAppContext` capture。所有 v1.2 的 CPU／VRAM 成本帳留在 app。

**優點**：不 fork gpui、用 0.3.0 釋出的穩定 API；tile 路徑和 gpui 512² atlas 分界天然對齊；Engine 不動；不需自訂 shader；v1 的 sRGB-only 可由 pass-through 滿足；可在 Linux/Wayland、X11、Windows(D3D11) 用同一套 UI 概念。

**風險／未解**：
- 無法查 adapter texture limit（影響 tile trigger）與 VRAM 用量（影響 256 MB gate）；需要自建 wgpu 查詢／接受固定值／上游 PR。
- `RenderImage` 必須保有 CPU bytes（§4.2、§8.1），v1.2 的兩本預算要重新定義；顯示 render 在 CPU 和 VRAM 各佔一份。
- GPU 濾鏡只有 linear；tile 邊緣／fractional scaling 的銳利度要實測；目前 egui 的 NEAREST 是 per-texture 選項（`upload(..., false)`），gpui 沒有。
- 每幀上傳、inactive 淘汰與 64 MiB 的 gpui 行為與本專案 256 MB 政策不同；必須以 app 帳本為主並接受重傳。
- 棋盤格沒有 shader pattern，需 prototype 決定 quad vs 背景 texture；不能用每格 quad 違反 §3.8（不變量 24）。
- 截圖只能 headless；`test-support` 會拉入 dev 依賴與 feature unify；真視窗的 acceptance 需另立 smoke/manual。
- WSLg 真視窗（Wayland + lavapipe）、pinch、Windows D3D11 交叉編譯本票皆未實證。
- 圖片多幀 `img` 動畫不可用；所有動畫需自己驅動（符合 v1.2，但 UI 工作增加）。

### 路線 B：pin/維持 fork，擴充 gpui 的 renderer／texture API

**做法**：把 gpui、`gpui_platform`、`gpui_renderer_wgpu`/d3d11 以 git rev 或 vendor fork；新增公開 API：直接建立/更新專案 texture（或 expose 現有 texture 的 wgpu handle）、可設定 nearest filter、自訂 shader/棋盤格 pattern、查詢 adapter limits 與 atlas bytes、真實視窗 readback/screenshot；UI 可把 Engine 的 tile buffer 直接上傳，不需要 `RenderImage` 的 CPU 副本長期存活（視 API 設計）。

**優點**：能精確控制 256 MB VRAM、nearest、checker shader、上傳時機、adapter 上限與 `cargo shot` 的真實 readback；未來影片/自訂 renderer 的可能路徑。

**風險**：gpui pre-1.0 且活躍，fork 維護成本高；與地圖「pin release」與版本策略衝突（要跟 Zed 上游 rebase）；Windows D3D11 與 Linux wgpu 兩個 renderer 都要改；自訂 texture 生命週期與 gpui atlas 的互動難度高；是實作票的大範圍工作。若要做，先以「只 patch 最少的查詢/readback API」或上游 PR 為目標，而不是長期 fork。

### 路線 C（保險）：UI-agnostic view model + 兩個後端短暫並存

**做法**：先把 `viewer.rs` 的狀態機／tile 政策／crop geometry 抽成不依賴 egui/gpui 的 view model（或 adapter trait）；gpui 版先只接畫布與必要控制項，egui 版保留成 fallback 直到 gpui 版通過 acceptance。地圖 `Not yet specified` 的「UI 與 Engine 整合邊界」正是這條；代價是 UI 行為在兩邊重複維護與雙倍的 shot/acceptance 矩陣。

**風險**：抽 view model 本身就是大重構；兩個後端行為漂移；地圖偏好一次切換或兩套並存尚未定；需先投入 UI-agnostic 邊界的決策票。但可降低 gpui 的 WSLg/Wayland/截圖不確定性的風險，保留回滾。

**建議**：先開一個 prototype 票走路線 A 的最小切片（顯示一張 8000×8000 的 tiled 圖、fit/actual/zoom/pan、crop overlay、透明 PNG、截圖），同時驗證 WSLg Wayland 真視窗、adapter limits、tile 上傳/256 MB 帳與 idle CPU；若 adapter limit／VRAM API／nearest／screenshot 任一成為 acceptance gate，再決策是否走 B（或 C）。§10 的未確認事項就是 prototype 的驗收清單。

---

## 10. 未確認事項（prototype／決策票要驗）

1. gpui 0.3.0 在 WSLg 的 Wayland + llvmpipe Vulkan 上實際開窗與 present（本次 probe 已證明 headless 離屏路徑可用，但未開真視窗）。
2. gpui 的 wgpu 31 在 llvmpipe 上的 `max_texture_dimension_2d`（預期 8192；headless device 建立已由 probe 確認）；adapter 上限無公開 API 的替代方案。
3. 512² tile 在 gpui atlas（≤512 packed 進 1024²）的實際 VRAM 用量、淘汰與重傳成本；與 256 MB／per-frame 16 MB 帳的對齊方式。
4. 只上傳「可見＋一圈」tile 的正確做法與 seam／fractional scaling 表現；>100% 的 clear／blurry 是否可接受。
5. 棋盤格在 gpui 的實作與每幀成本（quad vs 背景 sprite vs 上游 shader）。
6. crop overlay 的 pointer capture／hit test／cursor 手感；雙擊、middle-drag、滾輪、pinch 在 WSLg 的 parity（Wayland protocol；Weston 是否支援）。
7. headless `cargo shot` 的可行性：`HeadlessAppContext` + `WgpuHeadlessRenderer` 在 WSLg lavapipe 上的最小 capture 已由 probe 證明（§6.4）；尚未驗的是等待 Engine 非同步結果的驅動方式、`test-support` feature 對產品建置的影響、Windows 沒有 headless renderer。
8. 真實視窗的 screenshot 替代（X11 scap、Windows capture、或上游 API）；Wayland 的 screen-capture 目前是 Err。
9. `gpui_platform_linux` 的 X11 idle refresh timer 對 idle CPU <1% 的影響（Wayland 無）。
10. Windows 測試建置（mingw 交叉編譯 D3D11/windows crate）與 D3D11 的 texture limit／`gpu_specs`（None）。
11. gpui 0.3.0 的 `img` 多幀動畫與 `request_animation_frame` 在 window inactive 時的行為，以及和本專案動畫播放控制的接法。
12. 本專案現行 `wgpu`（30.0.2）與 gpui（31.0.1）並存於 lockfile 的建置成本；是否會影響其他依賴（例如將來的影片路徑）。

---

## 參考資料（皆為 2026-12-15 查詢／tag v0.3.0）

- crates.io：[gpui](https://crates.io/crates/gpui)、[gpui_platform](https://crates.io/crates/gpui_platform)、[gpui_renderer_wgpu](https://crates.io/crates/gpui_renderer_wgpu)、[gpui_platform_windows](https://crates.io/crates/gpui_platform_windows)。
- git tag v0.3.0（`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`）：[repo](https://github.com/zed-industries/gpui/tree/v0.3.0)。
- 官方 docs：[Linux](https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/platforms/linux.md)、[Testing](https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/concepts/testing.md)、[README](https://github.com/zed-industries/gpui/blob/v0.3.0/README.md)。
- 本專案：`src/app/viewer.rs`（`MAX_ZOOM`、texture upload、`paint_image` 路徑、tile/`paint_checker`、`request_repaint`、crop）、`src/render/mod.rs`（`TILE`、`VRAM_BUDGET`、`UPLOAD_BUDGET`、`visible_tile_keys`、`tile_pixels`）、`src/app/capture.rs`（egui screenshot harness）。
- Spec：`docs/spec/v1.md` §3.4（>100% nearest）、`docs/spec/v1.2.md` §3.4／§3.5／§3.8（budgets／invariants）、`docs/acceptance-v1.2.md`（idle、VRAM、screenshots）。
- 本機量測：`scripts/env-probe.sh`；既有 `.worktrees/_scratch/**/*.log` 的 `wgpu adapter ... texture_limit=8192`（llvmpipe Vulkan）。
