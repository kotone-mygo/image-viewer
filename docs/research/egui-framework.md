# egui 作為影像檢視器框架的可行性

- **研究票**：[kotone-mygo/image-viewer#2](https://github.com/kotone-mygo/image-viewer/issues/2)（地圖 [#1](https://github.com/kotone-mygo/image-viewer/issues/1)）
- **日期**：2026-12-08
- **範圍**：Linux 優先（Wayland／X11）、跨平台程式碼前提下的 UI 框架選型；只回答「egui 能不能做」與「該用哪個後端」，不寫實作程式碼。
- **方法**：只採 primary sources——crates.io API、docs.rs（由 crate 原始碼產生）、上游 GitHub 原始碼／CHANGELOG／release、字型上游與授權檔。所有版本號都是 2026-12-08 當天查詢的結果，不憑記憶。
- **限制**：本票沒有編譯任何程式、也沒有跑 GUI；標記「本票實測」的數字（字型子集大小）是在本工作區用 `fontTools` 量出來的，其餘都是文件／原始碼陳述。

---

## 0. 結論摘要

**egui／eframe 足以承擔 v1，而且建議繼續用**；但有四個限制必須在架構第一天就設計進去，否則會在實作中期變成阻礙：

| 問題 | 結論 | 證據 |
| --- | --- | --- |
| 版本／維護 | egui 0.38.0（2026-12-01），約 6–10 週一版，主線活躍 | [crates.io](https://crates.io/crates/egui)、[CHANGELOG](https://github.com/emilk/egui/blob/0.38.0/CHANGELOG.md) |
| 後端 | **wgpu 是 eframe 預設且主力維護的路徑**；glow 是唯一有內建 mipmap 的路徑 | [eframe features](https://docs.rs/crate/eframe/0.38.0/features)、[TextureOptions](https://docs.rs/egui/0.38.0/egui/struct.TextureOptions.html) |
| 大圖 | egui **不檢查**使用者 texture 尺寸；超過 GPU 上限直接送後端，必須自己分塊 | [RawInput::max_texture_side](https://docs.rs/egui/0.38.0/egui/struct.RawInput.html#structfield.max_texture_side)、[wgpu renderer](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs#L786-L795) |
| mipmap | **wgpu 後端沒有 mipmap**（`mip_level_count: 1`）；只有 glow 會 `glGenerateMipmap` | [egui-wgpu renderer](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs#L786-L795)、[egui_glow painter](https://github.com/emilk/egui/blob/0.38.0/crates/egui_glow/src/painter.rs#L639-L641) |
| CJK | eframe 0.37+ **預設載入系統字型**（fontconfig），不內嵌也能顯示繁中；要可重現就內嵌 Noto Sans TC 子集（本票實測 1.87 MB 起） | [system_fonts PR](https://github.com/emilk/egui/pull/8512)、[egui_system_font_provider](https://github.com/emilk/egui/tree/main/crates/egui_system_font_provider) |
| 拖放 | **X11 可用、Wayland 收不到事件**（winit 0.30 的 Wayland backend 沒有 drag-and-drop） | [winit 0.30.13 原始碼](https://github.com/rust-windowing/winit/tree/v0.30.13/src/platform_impl/linux/wayland)、[issue #8805](https://github.com/emilk/egui/issues/8805) |
| 開檔對話框 | rfd 0.18 預設走 XDG Desktop Portal，不需要 GTK 開發標頭 | [rfd docs](https://docs.rs/rfd/0.18.0/rfd/#linux--bsd-backends) |
| 無障礙 | 有 AccessKit（Linux 走 AT-SPI），但仍有具體 open bug | [issue #8917](https://github.com/emilk/egui/issues/8917)、[#2647](https://github.com/emilk/egui/issues/2647) |
| 視窗狀態 | 需要 `persistence` feature（非預設）；**Wayland 拿不到視窗位置，無法還原位置** | [NativeOptions::persist_window](https://docs.rs/eframe/0.38.0/eframe/struct.NativeOptions.html#structfield.persist_window)、[ViewportInfo](https://docs.rs/egui/0.38.0/egui/struct.ViewportInfo.html#structfield.inner_rect) |

---

## 1. 版本、維護狀態與 release 節奏

### 1.1 目前版本（2026-12-08）

| crate | 最新穩定版 | 發佈日 | 備註 |
| --- | --- | --- | --- |
| `egui` | **0.38.0** | 2026-12-01 | Apache-2.0 |
| `eframe` | **0.38.0** | 2026-12-01 | `egui` 的官方 native/web 框架 |
| `egui_extras` | 0.38.0 | 2026-12-01 | image／gif／webp／svg loaders 都在這裡 |
| `egui-wgpu`／`egui_glow` | 0.38.0 | 2026-12-01 | 兩個 renderer backend |
| `egui_system_font_provider` | 0.38.0 | 2026-12-01 | 系統字型 fallback（見 §4.2） |
| `wgpu` | **31.0.1** | 2026-12-05 | eframe 0.38 依賴 `^30`，**落後一個 major** |
| `winit` | **0.30.13** | 2026-03-02 | 0.31 仍在 beta（0.31.0-beta.4，2026-10-24） |
| `rfd` | 0.18.0 | 2026-11-07 | 檔案選擇器（見 §5.1） |
| `accesskit` | 0.25.2 | 2026-10-25 | 無障礙語意樹 |
| `image` | 0.25.10 | 2026-03-10 | 解碼用；`egui_extras` 也依賴它 |
| `fast_image_resize` | 6.2.0 | 2026-11-20 | CPU 縮放（sRGB 正確性見 §3.4） |

來源：[crates.io/crates/egui](https://crates.io/crates/egui)、[eframe](https://crates.io/crates/eframe)、[wgpu](https://crates.io/crates/wgpu)、[winit](https://crates.io/crates/winit)、[rfd](https://crates.io/crates/rfd)、[accesskit](https://crates.io/crates/accesskit)、[image](https://crates.io/crates/image)、[fast_image_resize](https://crates.io/crates/fast_image_resize)。
eframe 0.38 的實際依賴條件可由 crates.io API 讀出：`wgpu ^30.0`、`winit ^0.30.13`、`egui ^0.38`（[eframe 0.38.0 dependencies](https://crates.io/crates/eframe/0.38.0/dependencies)）。

> **依賴落差的意義**：如果之後要接影片（wgpu 紋理互導）或任何需要 `wgpu 31` 的 crate，就會撞到版本衝突；`winit` 0.31 也還沒穩定，而 eframe 綁在 0.30。這是「egui 生態吃版本」的具體成本，必須接受或 Pin 住。

### 1.2 Release 節奏

`eframe` CHANGELOG 的版本日期（[來源](https://github.com/emilk/egui/blob/0.38.0/crates/eframe/CHANGELOG.md)）：

| 版本 | 日期 | 間隔 |
| --- | --- | --- |
| 0.33.0 | 2025-10-09 | — |
| 0.34.0 | 2026-03-26 | ~5.5 個月（含 0.33.x patch） |
| 0.35.0 | 2026-06-25 | 3 個月 |
| 0.36.0 | 2026-08-05 | 6 週 |
| 0.37.0 | 2026-10-15 | 10 週 |
| 0.38.0 | 2026-12-01 | 6.5 週 |

近一年是 **6–10 週一個 minor**，而且每個 minor 都帶 breaking change（例：0.34.0「More `Ui`, less `Context`」、0.37.0 新增 `system_fonts`、0.38.0 改 `ColorImage` 內部結構）。對個人專案的實務意義：**Pin 住版本、每次升級當一個獨立任務**，不要讓 `cargo update` 自由浮動。

### 1.3 維護狀態

- repo 活躍度：`emilk/egui` 32.7k stars、2026-12-07 仍有 push、近 90 天至少 100 個 commit（GitHub API 單頁上限）——[repo](https://github.com/emilk/egui)。
- 商業支持：egui 是 [Rerun](https://rerun.io) 的 UI 基礎，主要作者 emilk 在 Rerun 任職，這也是它能長期維持節奏的原因（[README](https://github.com/emilk/egui#readme)）。
- 0.38.0 的發展方向對本專案有利：新增 [`egui::EmbeddedView`](https://github.com/emilk/egui/releases/tag/0.38.0)，可以把原生 widget（例如 libmpv 影片畫面、WebView）嵌進 egui，正好對應「影片播放」這條重量級格式需求。

---

## 2. 渲染後端：`wgpu` vs `glow` 在 Linux 的差異

### 2.1 eframe 的預設與選項

- `eframe` 的 default features 是：`accesskit, clipboard, default_fonts, links, system_fonts, wayland, web_screen_reader, wgpu, winit/default, x11`；**`glow` 不在預設裡**（[eframe features](https://docs.rs/crate/eframe/0.38.0/features)）。
- 後端由 [`eframe::Renderer`](https://docs.rs/eframe/0.38.0/eframe/enum.Renderer.html) 選擇：`Glow`（`egui_glow`）或 `Wgpu`（`egui_wgpu`）。
- 兩者共用同一套 `egui` 繪製指令，切換成本主要在「自己建立的 GPU 資源」與 feature 設定，不在 UI 程式碼。

### 2.2 功能差異（對影像檢視器真正有影響的）

| 面向 | `wgpu` | `glow` |
| --- | --- | --- |
| 圖形 API | Vulkan（Linux 預設）、可退回 GL/GLES | OpenGL 3.3+／GLES（透過 glutin/EGL） |
| mipmap | **沒有**：egui 建立的 texture 是 `mip_level_count: 1`（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs#L786-L795)） | **有**：`TextureOptions::mipmap_mode` 有值就 `glGenerateMipmap`（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui_glow/src/painter.rs#L639-L641)） |
| texture 上限查詢 | `device.limits().max_texture_dimension_2d`（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/winit.rs#L458-L462)） | `GL_MAX_TEXTURE_SIZE`（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui_glow/src/painter.rs#L169)） |
| sRGB framebuffer | 偏好 `Rgba8Unorm`／`Bgra8Unorm`（非 sRGB）；若只能拿到 sRGB 格式會警告並換 shader entry point（[格式選擇](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/lib.rs#L422-L437)、[警告](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs#L440-L445)） | `srgb_textures = false`，明確要求「sRGB-unaware」texture，並關掉 `FRAMEBUFFER_SRGB`（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui_glow/src/painter.rs#L177-L184)） |
| 自訂 texture／sampler | `register_native_texture_with_sampler_options`，可自帶 `SamplerDescriptor`（含 mipmap filter、address mode）（[docs](https://docs.rs/egui-wgpu/0.38.0/egui_wgpu/struct.Renderer.html#method.register_native_texture_with_sampler_options)） | 只能透過 `TextureOptions`；mip 由 egui 產生 |
| 取得 GPU 控制權 | `eframe::Frame::wgpu_render_state()`（[docs](https://docs.rs/eframe/0.38.0/eframe/struct.Frame.html#method.wgpu_render_state)）→ device/queue/renderer | `CreationContext::gl`（GL context） |
| 影片／外部 GPU 影像 | 與 Vulkan/VA-API/dmabuf 互導較自然；`EmbeddedView` 可放原生播放器 | 需走 GL texture 匯入 |
| 依賴重量 | `wgpu` + `naga` 等，編譯時間與 binary 較大 | 較輕，但需要系統 GL 驅動 |

`TextureOptions` 的官方註解是關鍵證據：**「How to filter between texture mipmaps… This may not be available on all backends (currently only `egui_glow`).」**（[docs.rs](https://docs.rs/egui/0.38.0/egui/struct.TextureOptions.html)）。

### 2.3 Linux（Wayland／X11）的具體坑

1. **Wayland 沒有拖放**（對本專案是硬傷，因為 UX 基線要求拖放）。
   winit 0.30.13 的 Wayland backend 原始碼中完全沒有 `wl_data_device`／`data_device` 相關實作，而 X11 backend 有完整的 XDND（[Wayland 目錄](https://github.com/rust-windowing/winit/tree/v0.30.13/src/platform_impl/linux/wayland)、[X11 dnd.rs](https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/linux/x11/dnd.rs)）。後果是 eframe 在 Hyprland／Sway／GNOME Wayland 上收不到 `DroppedFile`；上游 issue [#8805](https://github.com/emilk/egui/issues/8805)（2026-10-30，仍 open）提供了 winit 0.30.13 的 backport patch，但需要 `[patch.crates-io]` 覆蓋 winit——本專案不建議為了 v1 去 fork winit。
   > 這是「後端」與「平台」交界的坑，換 `glow`／`wgpu` 都一樣，因為問題在 winit 的 Wayland backend。

2. **Wayland 拿不到視窗位置**，所以無法「還原上次位置」，`NativeOptions::centered` 也無效。
   eframe 文件直接寫 `centered` 的「Platform specific: **Wayland desktop currently not supported.**」（[NativeOptions](https://docs.rs/eframe/0.38.0/eframe/struct.NativeOptions.html#structfield.centered)）；`ViewportInfo::inner_rect`／`outer_rect` 在 Wayland 永遠是 `None`（[ViewportInfo](https://docs.rs/egui/0.38.0/egui/struct.ViewportInfo.html#structfield.inner_rect)）。這是 Wayland 協定本身的限制，不是 egui 的 bug。

3. **Wayland 的持續重繪／frame callback 曾出過包，最近才修**：
   - 0.37.0「Keep running on Wayland when frame callbacks stop」（[PR #8631](https://github.com/emilk/egui/pull/8631)）
   - 0.38.0「Fix continuous repaint on Wayland while a textedit is focused」（[PR #8906](https://github.com/emilk/egui/pull/8906)）
   這代表 Wayland 路徑仍在「邊用邊修」階段，遇到怪行為要先確認是不是已修的版本。

4. **glow 在 Linux 需要 GL 3.3+／相容 profile**：0.37.0「Fall back to a compatibility-profile OpenGL context」（[PR #8655](https://github.com/emilk/egui/pull/8655)）就是為了老驅動／VM；glow 也依賴 glutin（[eframe 依賴](https://crates.io/crates/eframe/0.38.0/dependencies)），在部分 NVIDIA + Wayland 組合上比 Vulkan 更容易出問題（此點為社群經驗，本票未實測）。

5. **wgpu surface 生命週期**曾需要專門修（0.34.3「wgpu surface lifecycle fixes」，[CHANGELOG](https://github.com/emilk/egui/blob/0.38.0/crates/eframe/CHANGELOG.md)）；目前 0.38 沒有已知的 surface 相關 open issue（未逐一 triage）。

### 2.4 後端建議

**用 `wgpu`（eframe 預設），`glow` 當作 escape hatch，不要同時支援兩者。**

理由：
- wgpu 是 eframe 的預設路徑、也是 Rerun 在生產環境用的路徑，功能與修正優先度高（[features](https://docs.rs/crate/eframe/0.38.0/features)）。
- 我們**本來就得自己管大圖紋理**（§3.1），因此「wgpu 沒有內建 mipmap」這個缺點可以自己補：用 `wgpu_render_state()` 建 texture + mip chain + 自訂 sampler，再註冊回 egui。
- 反之，若選 glow 只為了「免費 mipmap」，會同時綁死 GL 驅動相容性，且之後影片／GPU 互導會更難走。
- 真的遇到 Vulkan 驅動問題時，`eframe` 換 `Renderer::Glow` + 一組 feature flag 就能跑，成本可控（前提是自訂紋理程式碼要 `cfg` 隔離）。

---

## 3. 影像顯示能力

### 3.1 GPU texture 尺寸上限與分塊（tile）

- wgpu 的 `Limits::default()`：`max_texture_dimension_2d = 8192`；`downlevel_defaults()`（含 WebGL2 路線）是 **2048**（[wgpu Limits](https://docs.rs/wgpu/30.0.0/wgpu/struct.Limits.html)）。實際值由 adapter 決定，桌機獨顯常見 8192–16384。
- egui 會向後端查上限放進 `RawInput::max_texture_side`，但文件寫得很清楚：這是 **「Maximum size of one side of the font texture」**，預設 2048（[RawInput](https://docs.rs/egui/0.38.0/egui/struct.RawInput.html#structfield.max_texture_side)）。整個 egui 0.38 原始碼裡 `max_texture_side` 只用於 glyph atlas，**上傳使用者 texture 時不做任何尺寸檢查**——超過就是 wgpu 驗證錯誤／panic。
- 結論：**任何超過 `max_texture_side` 的圖都必須自己切 tile**。一張 20000×15000 的圖若整張上傳，就算 GPU 撐得住，RGBA 也要 1.2 GB VRAM，不可行。
- 分塊需要的能力 egui 都有：
  - `TextureManager` / `TextureHandle::set_partial(pos, image, options)` 可局部更新（[docs](https://docs.rs/epaint/0.38.0/epaint/struct.TextureHandle.html#method.set_partial)）——適合「解碼中逐條帶狀上傳」。
  - `egui::Image::new((texture_id, size))` 可直接畫任意 `TextureId`，含 `TextureId::User`，所以自建 wgpu texture 也能被 egui 畫出來。

### 3.2 現成的 tiled viewer／crate

| 名稱 | 狀態 | 評估 |
| --- | --- | --- |
| [`egui-large-image`](https://crates.io/crates/egui-large-image) 0.1.0（2026-09-30） | 39 次下載，個人專案 | 功能對位：worker thread 切 tile、上傳預算、可見範圍 culling、dirty rect、`PORTABLE_TILE_SIDE`；README 直接說明「egui 一次上傳整張 texture、後端只接受到 `max_texture_side`」（[README](https://github.com/Vasyanator/egui-large-image)）。**成熟度不足，適合當參考實作而非直接依賴** |
| [`egui-pop-viewport`](https://crates.io/crates/egui-pop-viewport) 0.22.0（2026-12-04） | 2.9k 下載 | 泛用 tiled image viewport（pan/zoom），可評估 |
| [`oculante`](https://crates.io/crates/oculante) 0.9.6 | 15 萬下載的實際影像檢視器 | 證明 egui 可以撐起完整檢視器，但它用 `notan` 當平台層 + 自寫 wgpu 29 renderer，**不是 eframe**（[deps](https://crates.io/crates/oculante/0.9.6/dependencies)），可讀原始碼參考其 texture 管理 |
| `egui_extras` image loader | 官方 | 整張解碼後一次上傳，**沒有分塊、沒有縮圖**；只適合小圖／縮圖清單（[egui_extras features](https://docs.rs/crate/egui_extras/0.38.0/features)） |

### 3.3 mipmap 與縮放取樣

- `TextureOptions` 提供 `magnification`／`minification`（`Nearest`／`Linear`）、`wrap_mode`、`mipmap_mode`（[docs](https://docs.rs/egui/0.38.0/egui/struct.TextureOptions.html)）。
- **只有 glow 會生成 mipmap**；wgpu 路徑建立 texture 時 `mip_level_count: 1`（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs#L786-L795)）。
- 沒有 mipmap 的後果：把 8000px 的圖縮到 800px 顯示時，GPU 只做 bilinear，取樣點稀疏 → 摩爾紋／細節閃爍。這在影像檢視器是**看得見的品質問題**。
- 三條可行路線：
  1. **CPU 先縮到顯示尺寸**（推薦，見 §3.5）：用 `fast_image_resize` 產生「螢幕解析度」的 texture，最小化時根本不需要 mipmap。
  2. 自建完整 mip chain（wgpu）：`mip_level_count = 1 + log2(max(w,h))`，用 compute/render pass 逐級降採樣，配 `register_native_texture_with_sampler_options` 指定 `mipmap_filter`。控制力最好，但要自己寫 GPU 程式碼。
  3. 切到 glow，用 `TextureOptions::mipmap_mode`（一行設定）。代價見 §2.4。
- 放大（100%→400%）時要用 `Nearest` 才不會糊；`egui-large-image` 的 README 也是這樣建議（切換 `TextureOptions`），這點 egui 支援沒問題。

### 3.4 sRGB 處理

- egui 的整個管線是 **sRGB-unaware**：texture 以 `Rgba8Unorm` 建立（不是 `Rgba8UnormSrgb`），framebuffer 也偏好非 sRGB 格式（[renderer.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs#L786-L795)、[preferred_framebuffer_format](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/lib.rs#L422-L437)）；glow 端則註明 `srgb_textures = false`、關閉 `FRAMEBUFFER_SRGB`（[painter.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui_glow/src/painter.rs#L177-L184)）。
- 對「v1 只假設 sRGB」這個前提來說，這是**好事**：8-bit sRGB 位元組直接進 texture，輸出也不做 gamma 轉換，畫面與其他看圖軟體一致，不會有「偏亮／偏暗」。
- **但 GPU 端的縮放是在 gamma space 做的**：bilinear 在非線性空間平均，縮小會偏暗、細節失真。正確做法是「先轉 linear → 縮放 → 轉回 sRGB」，這正是 `fast_image_resize` 提供 `create_srgb_mapper()` 的原因（[README](https://github.com/cykooz/fast_image_resize#resize-with-non-linear-color-space)）。
- 建議：**所有大幅縮小都在 CPU 用 sRGB-correct 路徑做**（見 §3.5）；GPU 只負責 1:1 與小幅縮放。這樣不需要線性 framebuffer、也不需要 ICC（符合 v1「只做 sRGB」）。

### 3.5 建議的影像管線架構（給規格用）

三層，依顯示倍率決定用哪一層：

1. **Display-res 層（預設）**：解碼 → （必要時）用 `fast_image_resize` 帶 sRGB mapper 縮到「視窗尺寸 × pixels_per_point」→ 上傳單一 texture。這條路 99% 的操作（fit、瀏覽、縮圖）都不會碰到 GPU 上限，也不需要 mipmap。
2. **Tile 層（> `max_texture_side` 或 100% 檢視）**：把原圖切成 1024–2048 的 tile（依 `max_texture_side` 取 1/4 左右），只上傳可見 tile，平移到邊界時補相鄰 tile；參考 `egui-large-image` 的 `UploadBudget`（每幀限量）與 culling 設計。
3. **1:1 層**：滑鼠位置對應原圖像素，用 `Nearest` 取樣；此時不需要縮放品質，只需要座標正確與 tile 邊界無縫（tile 之間要留 0.5px 重疊或使用 clip rect 對齊）。

解碼記憶體是另一個上限：20000×20000 RGBA8 = 1.6 GB。v1 應在解碼階段就縮小（支援縮放解碼的路徑，例如 JPEG 的 DCT scaling）或用 `image` 的 `ImageReader::with_limits` 直接拒絕過大圖，這件事屬於解碼 backend 票，但**分塊設計必須假設「完整 RGBA 可能不存在」**，改用「解碼器 → 帶狀輸出」的介面。

---

## 4. 中文（CJK）文字與 IME

### 4.1 egui 內建字型不含 CJK

`epaint_default_fonts` 0.38.0 內附的字型只有：

| 檔案 | 大小 | 覆蓋 |
| --- | --- | --- |
| `Ubuntu-Light.ttf` | 356 KB | Latin／Greek／Cyrillic |
| `Hack-Regular.ttf` | 304 KB | Latin（monospace） |
| `NotoEmoji-Regular.ttf` | 412 KB | emoji（彩色） |
| `emoji-icon-font.ttf` | 320 KB | icon |

（來源：[crates/epaint_default_fonts/fonts](https://github.com/emilk/egui/tree/0.38.0/crates/epaint_default_fonts/fonts)；大小為本票從 crate tarball 量測。）
官方說明：**「The default egui fonts cover Latin, Greek, and Cyrillic. When egui is asked to render e.g. Japanese, Arabic, or Devanagari, it draws `◻`.」**（[egui_system_font_provider README](https://github.com/emilk/egui/tree/main/crates/egui_system_font_provider)）

### 4.2 eframe 0.37+ 預設用系統字型補字（重要）

- 0.37.0 新增 `system_fonts` feature **且預設開啟**（[PR #8512](https://github.com/emilk/egui/pull/8512)、[eframe features](https://docs.rs/crate/eframe/0.38.0/features)）。
- 作法是透過 [`fontique`](https://crates.io/crates/fontique) 走各平台的 font fallback（Linux 是 fontconfig），把命中的字型檔 mmap 進來當 fallback（[README](https://github.com/emilk/egui/tree/main/crates/egui_system_font_provider)）。
- eframe 對應的開關是 `NativeOptions::system_font_fallback`，預設 `true`；文件同時提醒：**「Turn this off if you bundle fonts that cover everything your app shows, or if you need identical text rendering on all machines.」**（[NativeOptions](https://docs.rs/eframe/0.38.0/eframe/struct.NativeOptions.html#structfield.system_font_fallback)）
- 系統 emoji 字型目前被跳過（bitmap/彩色字形 epaint 還不支援）。

**這是 0.37（2026-10-15）才有的新功能**，也就是說「繁中不用內嵌字型」這件事在 egui 上只有兩個月歷史，屬於新路徑、覆蓋度要看發行版裝了什麼字型。

### 4.3 內嵌字型的成本（本票實測）

用 `NotoSansTC[wght].ttf`（Google Fonts，OFL）與 `fontTools 4.69.1` 子集化，量到的結果：

| 方案 | 字元數 | 檔案大小 |
| --- | --- | --- |
| 完整 variable font（上游原檔） | 全 CJK | **11.94 MB**（11,941,968 bytes） |
| 實例化 `wght=400` 的 static | 全 CJK | 7.15 MB |
| static + Big5 全字集子集 | 13,888 | **4.83 MB** |
| static + Big5 一級字（常用）子集 | 5,604 | **1.87 MB** |
| static + Latin／全形標點子集 | ~300 | 53 KB |

指令：`pyftsubset NotoSansTC-w400.ttf --text-file=big5.txt --layout-features='' --no-hinting`（[fontTools subset 文件](https://fonttools.readthedocs.io/en/latest/subset/)）。

**兩個實務陷阱**：
1. 這個 variable font 的 `wght` 軸 **default 是 100（Thin）**，不是 400。直接 `include_bytes!` 原檔而不實例化，整個 UI 會變成細體。要嘛用 `FontTweak::coords` 指定 `wght=400`（epaint 支援 variable font 軸，見 [`FontData::variation_axes`](https://docs.rs/egui/0.38.0/egui/struct.FontData.html#method.variation_axes)），要嘛先 instance 成 static。
2. 內嵌字型是 **OFL 授權**：binary 內含字型時必須一併附上授權與著作權聲明（[OFL.txt](https://github.com/google/fonts/blob/main/ofl/notosanstc/OFL.txt)），所以「關於」對話框或打包目錄要放 license 檔。
3. 字形變體：Noto Sans CJK 系列同一家族有 SC／TC／JP／KR 版本，**繁中 UI 要用 TC 版**，否則「直」「骨」等字會出現日文或簡體字形。依賴系統 fallback 時，選到哪個 variant 由 fontconfig 的 locale 規則決定，**不可控**——這是「要可重現就內嵌」的最強理由。

### 4.4 建議

- **內嵌 Big5 一級字子集（1.87 MB）+ 保留系統 fallback**：UI 字串、檔名、常見地名都在一級字內；罕字（人名、古字）由 `system_fonts` 補，最壞情況顯示 `◻`，不會 panic。
- 若在意 binary 大小：1.87 MB 對一個影像檢視器（`image` + `wgpu` 的 binary 通常 20–40 MB）不算什麼，**不要**為了省 2 MB 去賭使用者的 fontconfig。
- 別忘了字型 atlas：egui 把 glyph 即時 rasterize 進 atlas，atlas 上限是 `min(max_texture_side, 16K)`（[glyph_atlas 原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/text/glyph_atlas.rs#L221)），並提供 `font_atlas_fill_ratio()` 監控。繁中 UI 常用字數百個不會滿，但如果要做「檔名預覽大量罕字」才需要擔心。

### 4.5 裁切數值輸入的 IME 行為

- egui 的 IME 介面是 `Event::Ime(ImeEvent)`（`Preedit`／`Commit`／`Enabled`／`Disabled`），由 `egui-winit` 把 winit 的 `WindowEvent::Ime` 轉進來（[Event docs](https://docs.rs/egui/0.38.0/egui/enum.Event.html#variant.Ime)）。
- `TextEdit` 會消費 `Event::Ime` 並把 commit 的字串插入（[原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui/src/widgets/text_edit/builder.rs#L1408)）。**這代表「用 key event 過濾數字」是錯的**：中文輸入法在組字期間送的是 preedit，數字可能是 commit 才出現，用 key filter 會把輸入法弄壞。
- 建議的裁切數值輸入做法：
  1. 優先用 [`DragValue`](https://docs.rs/egui/0.38.0/egui/widgets/struct.DragValue.html)（可拖、可點擊輸入、可設 `range`），它是 egui 對數值輸入的原生答案，不需要處理 IME。
  2. 若一定要 `TextEdit`：讓使用者自由輸入，`lost_focus()` 或按 Enter 時才 `parse::<f64>()`，失敗就還原舊值並顯示錯誤；不要在 `changed()` 裡即時拒絕字元，否則「12.」這種中間狀態會被吃掉。
  3. 寬高比鎖定用兩個獨立欄位 + 一個鎖頭 toggle，避免用單一字串解析 `1920x1080`（IME 全形「ｘ」會讓你多寫很多 normalize 邏輯）。
- 已知的 IME bug（都還會咬人）：
  - [#7975](https://github.com/emilk/egui/issues/7975)（2026-03-20，open）：Linux X11 + Fcitx5，preedit 文字不顯示在 `TextEdit` 裡。
  - [#2529](https://github.com/emilk/egui/issues/2529)：Fcitx5 下日文 IME 無效（同類問題的早期回報）。
  - [#8813](https://github.com/emilk/egui/issues/8813)（2026-11-02，open）：每幀 `request_focus` 會打斷組字——**如果你在裁切面板每幀搶焦點，中文輸入法會壞**，這是實作時很容易踩的雷。
  - [#7941](https://github.com/emilk/egui/issues/7941)：`IMEOutput` 缺少 hint／text／input type，無法告訴輸入法「這是數字欄位」。

---

## 5. 檔案選擇器、拖放、剪貼簿、HiDPI

### 5.1 檔案選擇器：rfd 0.18（XDG Desktop Portal）

- rfd 0.18.0（2026-11-07）在 Linux 有兩個 backend：**XDG Desktop Portal（預設）** 與 GTK（[docs](https://docs.rs/rfd/0.18.0/rfd/#linux--bsd-backends)）。
- 預設 features 是 `["xdg-portal", "wayland"]`（[rfd Cargo.toml](https://docs.rs/crate/rfd/0.18.0/source/Cargo.toml)），走 D-Bus 的 portal（或 `zenity` fallback），**不需要 GTK 開發標頭**，對打包（AppImage）友善。
- 若 portal 不存在（純 WM、精簡容器），要準備 fallback：`--file` 參數、最近開啟清單、或改用 `gtk3`／`gtk4` feature（但那就要系統 GTK）。
- 提供同步與非同步 API；在 egui 裡**不要在主執行緒呼叫同步 dialog**（會卡住事件迴圈），用 `AsyncFileDialog` + 每幀 poll，或開 thread。
- 補充：rfd 沒有「記住上次目錄」的內建持久化，`set_directory` 要自己接設定檔。

### 5.2 拖放

- egui 端 API 完整：`RawInput::dropped_files`／`hovered_files`，且 **egui 不讀檔內容**，要用 `DroppedFile::bytes()` 自己讀（[RawInput](https://docs.rs/egui/0.38.0/egui/struct.RawInput.html#structfield.dropped_files)）。
- 平台現實：
  - **X11：可用**（winit 有 XDND 實作，[dnd.rs](https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/linux/x11/dnd.rs)）。
  - **Wayland：不可用**（winit 0.30 Wayland backend 無 `wl_data_device`；[issue #8805](https://github.com/emilk/egui/issues/8805) 仍 open，需 patch winit）。
- 建議：v1 保留拖放（X11 會動），但**必須同時有 rfd 開檔與 CLI 參數**；在 Wayland 上於 UI 明確提示「此環境請用開啟檔案」，不要讓使用者對著視窗拖半天。

### 5.3 剪貼簿

- eframe 的 `clipboard` feature 預設開啟，Linux 端是 `arboard` + `smithay-clipboard`（Wayland data-control），兩者互為 fallback（[egui-winit Cargo.toml](https://github.com/emilk/egui/blob/0.38.0/crates/egui-winit/Cargo.toml)、[PR #8624](https://github.com/emilk/egui/pull/8624)）。
- 文字複製／貼上（含 `Ctrl+C/V/X` 與 PRIMARY selection）都支援；0.37 補上 X11／Wayland 的 PRIMARY selection（[PR #8428](https://github.com/emilk/egui/pull/8428)）。
- 圖片複製：`Context::copy_image(ColorImage)` → `OutputCommand::CopyImage`，egui-winit 有實作（[docs](https://docs.rs/egui/0.38.0/egui/struct.Context.html#method.copy_image)、[egui-winit 原始碼](https://github.com/emilk/egui/blob/0.38.0/crates/egui-winit/src/lib.rs)）。「複製目前顯示的影像到剪貼簿」可以直接做。

### 5.4 HiDPI 與多螢幕

- `egui` 的 `pixels_per_point = egui_zoom_factor * native_scale_factor`，native 值由 `egui-winit` 在 `ScaleFactorChanged` 時更新（[lib.rs#L61-L63](https://github.com/emilk/egui/blob/0.38.0/crates/egui-winit/src/lib.rs#L61-L63)、[lib.rs#L383-L390](https://github.com/emilk/egui/blob/0.38.0/crates/egui-winit/src/lib.rs#L383-L390)）。每個 viewport 各自有 `native_pixels_per_point`，所以「同一視窗移到不同螢幕」在 egui 層是被支援的。
- Wayland 的 fractional scaling：winit 0.30 有 `wp_fractional_scale_v1` 實作（[原始碼](https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/linux/wayland/types/wp_fractional_scaling.rs)），所以會拿到 1.25／1.5 這種非整數 ppp。
- X11 的 scale factor 是**全域**的，winit 由 RANDR 的實際 DPI（或 `Xft.dpi`）算出單一 factor（[randr.rs](https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/linux/x11/util/randr.rs#L18-L45)）→ **X11 下沒有 per-monitor DPI**，多螢幕不同縮放比例時一定有一邊不準。這是 X11 的限制，不是 egui 的。
- 已知 bug：[#7716](https://github.com/emilk/egui/issues/7716)（2025-11-15，open）「Drifting text when moving window」——視窗移到不同 DPI 螢幕時文字會漂移。實測前要有心理準備。
- 建議：把 `pixels_per_point` 當成「每幀都可能變」的值，所有與像素相關的計算（tile 尺寸、1:1 判定、縮圖快取 key）都要帶上 ppp，不要快取成常數。

---

## 6. 已知弱點

### 6.1 文字輸入

- `TextEdit` 是自繪的，沒有原生 text service：沒有系統拼字檢查、沒有原生右鍵選單（egui 自己畫一個）、沒有 platform 的輸入法 UI 定位控制。對「裁切寬高」這種小輸入框夠用，但別期待像 GTK 的文字編輯體驗。
- **沒有 bidi／複雜文字 shaping**：epaint 原始碼留有 `TODO(emilk): heed bidi characters` 與「need script-aware splitting once RTL/bidi support is added」（[unicode.rs](https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/text/unicode.rs#L15)、[text_layout.rs](https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/text/text_layout.rs#L1570)）。繁中不受影響（CJK 是 LTR、逐字斷行），但「預留 i18n」時若要做阿拉伯文／希伯來文就不可能。
- IME 的 bug 見 §4.5；另外 `IMEOutput` 資訊不足（[#7941](https://github.com/emilk/egui/issues/7941)）讓輸入法無法得知欄位型別。

### 6.2 無障礙（Accessibility）

- 有 AccessKit 整合：`eframe` 預設開 `accesskit`，Linux 走 `accesskit_unix`（AT-SPI／D-Bus）（[eframe features](https://docs.rs/crate/eframe/0.38.0/features)、[accesskit_winit 的 Cargo.toml](https://docs.rs/crate/accesskit_winit/0.34.2/source/Cargo.toml)）。egui 會為 widget 產生 [`accesskit::Role`](https://docs.rs/accesskit/0.25.2/accesskit/enum.Role.html)（`egui::Role` 就是它的 re-export）。
- 但 immediate-mode 的語意樹每幀重建，問題就出在這裡：
  - [#8917](https://github.com/emilk/egui/issues/8917)（2026-11-21，open）螢幕閱讀器的動作可能打到錯的 widget（ID 每幀變動）。
  - [#2647](https://github.com/emilk/egui/issues/2647)（2023 開至今）live region 沒實作——「換圖了」「載入中」這類狀態不會被朗讀。
  - [#7546](https://github.com/emilk/egui/issues/7546) 點擊螢幕閱讀器會讓 demo 凍結。
- 對「只有作者本人使用」的 v1，這是可接受的債；但**不要對外宣稱支援無障礙**。若日後要發佈，這是換框架的最強理由。

### 6.3 視窗狀態還原

- 需要開 `persistence` feature（**不在預設 features**，[eframe features](https://docs.rs/crate/eframe/0.38.0/features)），才會存 app state 與視窗幾何（[epi_integration.rs](https://github.com/emilk/egui/blob/0.38.0/crates/eframe/src/native/epi_integration.rs#L477-L500)）。
- 實際儲存的內容只有 root viewport 的：outer position（physical px）、inner size（points）、儲存當下的 scale factor、fullscreen、maximized（[WindowSettings](https://github.com/emilk/egui/blob/0.38.0/crates/egui-winit/src/window_settings.rs#L50-L57)）。
- 三個限制：
  1. **Wayland 無法還原位置**（`outer_position()` 不可得，見 §2.3），只能還原尺寸／最大化。
  2. 存的是 physical position + 當時的 scale factor；換螢幕／換縮放比例後，還原位置可能落在螢幕外（原始碼有處理，但這是長年 bug 區，0.37 才修過「Save window settings only from the root viewport」[#8661](https://github.com/emilk/egui/pull/8661)、「Improve window restoration logic」[#8687](https://github.com/emilk/egui/pull/8687)）。
  3. 多視窗只有 root 會被持久化（同上 PR #8661）。
- 另外 `persistence` 用 `ron` + `serde`，設定檔位置由 `persistence_path` 或平台預設決定（[NativeOptions](https://docs.rs/eframe/0.38.0/eframe/struct.NativeOptions.html#structfield.persistence_path)）。**設定檔 schema 版本遷移要自己做**，eframe 不管。

---

## 7. 次選方案：iced 與 GTK4

### 7.1 iced 0.14.0

| 項目 | 內容 | 來源 |
| --- | --- | --- |
| 版本／日期 | 0.14.0，**2025-12-07**（上一版 0.13.1 是 2024-09-19） | [crates.io](https://crates.io/crates/iced) |
| 維護 | repo 2026-12-05 仍有 push、32.2k stars；但**已 12 個月沒有 release** | [repo](https://github.com/iced-rs/iced) |
| 渲染 | `iced_wgpu` 依賴 **wgpu ^27**、`iced_winit` 依賴 winit ^0.30 | [deps](https://crates.io/crates/iced_wgpu/0.14.0/dependencies) |
| 架構 | Elm 式（Message/update/view）；有 `Image`、`Canvas`、`Svg`、`TextInput`、`TextEditor` widgets | [widget 目錄](https://docs.rs/iced/0.14.0/iced/widget/index.html) |
| IME | winit 的 `Ime::Preedit/Commit` 已轉成 iced 的 input method event | [conversion.rs](https://github.com/iced-rs/iced/blob/0.14/winit/src/conversion.rs#L320-L327) |
| 檔案選擇器 | **無內建**，慣例是自己接 `rfd` | widget 目錄中無 file dialog |
| 大圖 | 無分塊；`Image` 就是一張 texture | [Image widget](https://docs.rs/iced/0.14.0/iced/widget/image/index.html) |

**遷移成本**：UI 全部重寫（Elm 架構、沒有 immediate-mode 的「每幀重畫」心智模型），viewport 的 pan/zoom/裁切要改用 `Canvas` 手刻。影像管線（解碼、tile、mip、sRGB）可以整層重用，前提是它**不依賴 egui 型別**。
**相對優勢**：更嚴謹的 state 模型、`wgpu` 直接暴露（自訂 shader 容易）。**相對劣勢**：release 節奏慢、生態比 egui 小、沒有 `EmbeddedView` 這種原生 widget 嵌入機制。

### 7.2 GTK4（`gtk4` crate 0.11.5）

| 項目 | 內容 | 來源 |
| --- | --- | --- |
| 版本／日期 | 0.11.5，2026-09-20；MSRV 1.83 | [crates.io](https://crates.io/crates/gtk4)、[README](https://github.com/gtk-rs/gtk4-rs#readme) |
| 依賴 | 系統 GTK4 + GLib/Gio/Pango/Cairo/gdk-pixbuf（build 與 runtime 都要） | [deps](https://crates.io/crates/gtk4/0.11.5/dependencies) |
| 文字 | Pango/HarfBuzz → CJK、bidi、IME、字型 fallback 都是成熟的 | GTK 平台能力 |
| 無障礙 | 原生 AT-SPI，完整度最高 | 同上 |
| 檔案選擇器 | `GtkFileDialog`（GTK 4.10+）走 portal | GTK API |
| 影像 | `GdkTexture` 同樣受 GPU 上限限制；要自訂 zoom/pan 得用 `GtkDrawingArea` + `Snapshot` 自己畫 tile | — |
| 打包 | 需 GTK4 runtime（多數桌面已有），AppImage 要嘛依賴系統、要嘛 bundle（+數十 MB） | — |

**遷移成本**：最高。整個 UI 要在 GObject／signal 模型重寫，egui 的立即模式程式碼完全不能复用（只有純資料層可以）。換來的是原生 IME／無障礙／HiDPI／檔案對話框全部「免費」且成熟。

### 7.3 對照結論

| 需求 | egui | iced | GTK4 |
| --- | --- | --- | --- |
| 大圖分塊 | 自己做（有參考 crate） | 自己做 | 自己做 |
| mipmap | glow 有／wgpu 自己做 | 自己做 | 自己做 |
| 繁中 | 系統 fallback 或內嵌 | 需自帶字型（cosmic-text + 系統） | 原生 |
| Wayland 拖放 | **缺** | 同樣受 winit 限制 | 原生 |
| 無障礙 | 初階 | 初階 | 成熟 |
| 開發速度（個人專案） | 快 | 中 | 慢 |
| 相依重量 | 中 | 中 | 重（系統 lib） |

對「個人使用、Linux 優先、要快速長出功能」的 v1，egui 的取捨是合理的；GTK4 只有在「要發佈給別人、無障礙是硬需求」時才值得付出遷移成本。

---

## 8. 建議

1. **繼續用 egui，框架用 `eframe` 0.38.x，渲染後端用 `wgpu`（預設），`glow` 只作為遇到驅動問題時的備援，不同時支援兩者。**
   - Pin 版本（`eframe = "=0.38.0"` 或 `0.38`），升級當獨立任務；不要讓 `cargo update` 跨 minor。
   - 需要自訂紋理時用 `Frame::wgpu_render_state()`，把 GPU 程式碼集中在一個 module，讓上層與後端無關。

2. **影像管線採「display-res 優先、必要時分塊」**（§3.5）：
   - 預設把圖縮到視窗尺寸（CPU、sRGB-correct）再上傳，避免 mipmap 與 texture 上限兩個問題同時出現。
   - 超過 `max_texture_side` 或 100% 檢視時才進 tile 模式；tile 尺寸取 `max_texture_side / 4`，用 `set_partial` 或獨立 texture 上傳，並限制每幀上傳量。
   - 1:1 與放大用 `Nearest`，fit 用 `Linear`；所有縮放計算都帶 `pixels_per_point`。

3. **CJK：內嵌 `Noto Sans TC` 的 Big5 一級字子集（本票實測 1.87 MB），保留 `system_fonts` fallback 給罕字；關掉 `system_font_fallback` 的唯一理由是「要完全可重現」，那就得接受 fallback 消失。** 記得附 OFL 授權、把 `wght` 固定成 400。

4. **開檔：`rfd` 0.18（XDG portal）+ CLI 參數 + 最近檔案；拖放在 X11 照做，在 Wayland 顯示提示。** 不要為 Wayland 拖放去 fork winit（issue #8805 的 patch 尚未上游）。

5. **視窗狀態：開 `persistence`，但把它當「盡力而為」**——只還原尺寸／最大化／全螢幕，位置在 Wayland 一定失效；設定檔 schema 自己版本化（`version` 欄位 + migration），不要直接把 `egui` memory dump 當長期格式。

6. **裁切 UI：數值用 `DragValue`，需要文字輸入時用「commit 後驗證」而非 key filter；永遠不要在每幀 `request_focus`（會打斷 IME 組字，issue #8813）。**

7. **規格要明列的已知缺口**：Wayland 拖放、Wayland 視窗位置、無障礙、bidi、`wgpu` 無 mipmap。這五項不是「以後再說」，而是 v1 的介面與文案要反映的事實。

---

## 9. 風險與未驗證事項

| 風險 | 影響 | 緩解 |
| --- | --- | --- |
| egui 0.x 每 6–10 週 breaking change | 升級成本、長期維護疲勞 | Pin 版本；把 egui 呼叫集中在少數 module；每次升級跑一次手動 smoke test |
| `wgpu`／`winit` 版本落後（30 vs 31、0.30 vs 0.31 beta） | 與新 crate 衝突、無法用新功能 | 接受；需要時用 `[patch.crates-io]` 或等 eframe 升級 |
| Wayland 拖放缺失 | UX 基線的一項在 Wayland 不能用 | rfd + CLI + 最近檔案；UI 提示 |
| 大圖解碼記憶體（20000² RGBA = 1.6 GB） | OOM | 解碼階段縮小（JPEG DCT scaling）或用 `ImageReader::with_limits` 拒絕過大圖 |
| 字型子集缺字 | 罕字顯示 `◻` | 保留 `system_fonts` fallback；子集範圍寫進 build script 註解 |
| 無障礙不足 | 目前不影響（個人使用），未來若要發佈要重工 | 不要把 a11y 寫進 v1 承諾 |
| Vulkan 驅動問題（NVIDIA／Wayland） | 啟動失敗或畫面異常 | 保留 `glow` 建置路徑；錯誤訊息要能指示切換 |

**未驗證／本票沒有做的事**：
- 沒有實際編譯或跑 GUI，所以「Wayland 上拖放失敗」「fcitx5 preedit 不顯示」都是**引用 issue 與原始碼**，不是本機重現。
- 沒有 benchmark：tile 上傳吞吐、`fast_image_resize` 在 5000 萬像素圖上的耗時、egui 每幀 overhead，都還沒量。
- 沒有測 `glow` 的 `mipmap_mode` 在 partial update（`set_partial`）後是否會重新生成 mip chain（原始碼看起來只在整張上傳時 `generate_mipmap`，需實驗確認）。
- 沒有測 fractional scaling（1.25／1.5）下 egui 文字是否清晰；issue #7716 顯示此區仍有 bug。
- `rfd` 在沒有 portal 的環境（純 WM）的 fallback 行為沒有實測。
- 「繁中斷行／避頭尾（kinsoku）」epaint 的實作程度沒有查證；UI 短字串不受影響，但長檔名環繞可能需要自己處理。

---

## 10. 主要來源

- egui：<https://github.com/emilk/egui>、<https://crates.io/crates/egui>、<https://docs.rs/egui/0.38.0/egui/>
- eframe：<https://docs.rs/eframe/0.38.0/eframe/>、<https://github.com/emilk/egui/blob/0.38.0/crates/eframe/CHANGELOG.md>、<https://crates.io/crates/eframe/0.38.0/dependencies>
- 0.38.0 release notes：<https://github.com/emilk/egui/releases/tag/0.38.0>
- 後端原始碼：<https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs>、<https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/winit.rs>、<https://github.com/emilk/egui/blob/0.38.0/crates/egui_glow/src/painter.rs>
- wgpu limits：<https://docs.rs/wgpu/30.0.0/wgpu/struct.Limits.html>
- Textures／mipmap：<https://docs.rs/egui/0.38.0/egui/struct.TextureOptions.html>、<https://docs.rs/epaint/0.38.0/epaint/struct.TextureHandle.html>
- egui-large-image：<https://crates.io/crates/egui-large-image>、<https://github.com/Vasyanator/egui-large-image>
- oculante（egui 影像檢視器實例）：<https://crates.io/crates/oculante/0.9.6/dependencies>
- fast_image_resize（sRGB 縮放）：<https://github.com/cykooz/fast_image_resize>
- winit 0.30.13：<https://github.com/rust-windowing/winit/tree/v0.30.13>、X11 DnD <https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/linux/x11/dnd.rs>
- 字型：<https://github.com/emilk/egui/tree/0.38.0/crates/epaint_default_fonts/fonts>、<https://github.com/google/fonts/tree/main/ofl/notosanstc>、<https://fonttools.readthedocs.io/en/latest/subset/>
- IME／無障礙／視窗狀態 issues：#7975、#2529、#8813、#7941、#8917、#2647、#7546、#7716、#8805（皆為 `github.com/emilk/egui/issues/<n>`）
- rfd：<https://docs.rs/rfd/0.18.0/rfd/#linux--bsd-backends>
- iced：<https://crates.io/crates/iced>、<https://docs.rs/iced/0.14.0/iced/widget/index.html>
- GTK4：<https://crates.io/crates/gtk4>、<https://github.com/gtk-rs/gtk4-rs>
