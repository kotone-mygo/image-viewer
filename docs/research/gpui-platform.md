# GPUI 的平台、視窗與輸入能力（Linux／WSLg／Windows 測試建置）

- **研究票**：[kotone-mygo/image-viewer#29](https://github.com/kotone-mygo/image-viewer/issues/29)（地圖 [#28](https://github.com/kotone-mygo/image-viewer/issues/28)）
- **日期**：2026-12-15
- **版本 pin**：crates.io `gpui 0.3.0`／`gpui_platform 0.3.0`（2026-12-09 發佈），原始碼對應 git tag [`v0.3.0`](https://github.com/zed-industries/gpui/tree/v0.3.0) = [`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`](https://github.com/zed-industries/gpui/commit/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9)。本文所有 gpui 原始碼連結都指向這個 commit；`main` 在 2026-12-14 仍有提交、已帶未發佈的 crate 更名，不在本文範圍。
- **環境**：WSL2（Ubuntu 26.04，rustc 1.100.1）、WSLg；沒有 `/dev/dri`，Mesa llvmpipe（lavapipe）軟體 Vulkan。Windows 端是同一台主機的 Windows 11 x64（Intel Iris Xe Graphics）。
- **方法**：讀 `v0.3.0` 原始碼與官方文件、既有上游 CI、crates.io 依賴與 open issues；另外在 scratch 建了一個最小 gpui app（不是本專案程式碼）做本機實測。沒有改產品程式碼。
- **證據等級**：**[原始碼]**＝讀過 pin 住的原始碼；**[文件]**＝gpui 官方文件／crates.io；**[上游 CI]**＝gpui repo 的 CI 與 smoke example；**[issue]**＝上游 open issue 的報告，未在本機重現；**[實測]**＝本票實際跑的 binary（Linux 與 Windows 測試建置各一次）；**[推論]**＝由上述事實推得、未單獨驗證。

---

## 0. 結論摘要

**平台能力本身沒有查到會否決 Linux 遷移的已確認缺口。** 在 WSLg 上，gpui 0.3.0 的 Wayland 與 X11 後端都能開窗、繪製、接收鍵盤與滑鼠事件、攔截關窗；Wayland 走 wgpu 的 Vulkan backend（本機是 llvmpipe）。真正需要先決策的是 **Windows 測試建置的工具流程**，以及 **Wayland 的原生輸入／外殼限制要接受到什麼程度**。

| 題目 | 判定 | 主要證據 |
| --- | --- | --- |
| Linux Wayland／X11 | 兩者都能開窗與呈現；上游 CI 用 Xvfb／headless Sway 各跑一次軟體路徑 smoke | [原始碼]＋[上游 CI]＋[實測] |
| WSLg（無 GPU） | Wayland 與 X11 都能啟動；畫面、鍵鼠事件、關窗攔截都實測成功；Wayland 用 llvmpipe Vulkan | [實測] |
| 視窗外殼 | 標題、關窗攔截、全螢幕、視窗尺寸／最大化 API 都有；Wayland 無位置；圖示只有 X11 的 API；Wayland 沒有自動標題列 | [原始碼]＋[issue]＋[實測] |
| 桌面整合 | `rfd` 仍可用（且保留 filter 行為較完整）；Toolkit 自己也有 XDG portal 對話框、DnD、剪貼簿、activation 事件 | [原始碼]＋[推論] |
| 文字與輸入 | 內嵌字型、系統 fallback、CJK shaping、IME plumbing、快捷鍵／焦點、pointer capture、游標、滾輪都有；需要顯式選字型，且沒有內建文字輸入 widget | [原始碼]＋[實測] |
| 無障礙／fractional scaling | AccessKit 與 Wayland fractional-scale protocol 已接；仍有多個 open issue，依地圖屬「只記錄」 | [原始碼]＋[issue] |
| Windows 測試建置 | 官方只支援 MSVC；本專案的 `x86_64-pc-windows-gnu` release 交叉建置缺少 shader（build script 直接 panic）。先在 Windows 端用 SDK 的 `fxc.exe` 產生 `.cso`、再用 `GPUI_SHADERS_DIR`，本機可以完整 link 並在 Windows 以 D3D11 執行 | [文件]＋[原始碼]＋[實測] |

---

## 1. 版本、crate 結構與實際後端

- Linux 的 gpui 由 `gpui`（UI／app／window）＋`gpui_platform`（依 OS 選 backend）＋`gpui_platform_linux`（Wayland／X11）構成；`gpui_platform` 的 Linux 功能是 `wayland`、`x11`，要顯式開啟（crate 文件也這樣要求）。`gpui_platform_linux` 的這兩個 feature 都會帶入 `gpui_renderer_wgpu` 與 `accesskit_unix`。[^1][^2]
- Linux 的實際 renderer 是 **wgpu 31.0.1**（`gpui_renderer_wgpu`，Linux 上開啟 `vulkan`、`gles`、`wgsl` 等 feature），文字走 `cosmic-text 0.19.0`。[^3] 本機 log 也印出它枚舉到 `llvmpipe ... (Vulkan)` 與 `(Gl)` 兩個 adapter，最後選 Vulkan。[實測]
- Windows 的 backend 是 `gpui_platform_windows`，預設帶 `d3d11`；renderer 是 **Direct3D 11**（`gpui_renderer_d3d11`），文字走 **DirectWrite**，官方安裝文件不要求 `font-kit`。[^4]
- `gpui` 0.2.2 到 0.3.0 相隔約 14 個月；0.3.0 的 tag 是「Prepare v0.3.0 release」。README 明言 pre-1.0、可能 breaking change、**不承諾 MSRV**；本機 rustc 1.100.1 可編。對本專案的意思是要 pin 成對的 `gpui`／`gpui_platform` 版本，升級當獨立工作。[^5]

---

## 2. Linux：Wayland、X11、WSLg

### 2.1 後端選擇與實作範圍

- `select_backend` 的順序是：`WAYLAND_DISPLAY` 有值且開 `wayland` → Wayland；否則 `DISPLAY` 有值且開 `x11` → X11；兩者都沒有就 headless。**選定的 backend 連不上時不會自動改試另一個**（官方文件亦然）。[^6]
- Wayland 後端有：`wl_data_device`（檔案拖放、剪貼簿、primary selection）、`zwp_text_input_v3`（IME）、`wp_fractional_scale_v1`、`xdg-decoration`、AccessKit AT-SPI adapter、xkbcommon 鍵盤。X11 後端有：x11rb／XInput、`XIM`（IME）、XDND、剪貼簿、AccessKit AT-SPI adapter、以 `Xft.dpi`／RandR 算 scale。[^7][^8]
- Wayland 的 DnD 在 toolkit 層有實作（`wl_data_device`，§2.1），與 egui 時代 winit 0.30 的已知限制不同；但目前沒有原生 Wayland 或 WSLg 跨 Windows 拖放的實測。[原始碼；WSLg 未驗]

### 2.2 上游 CI 已經覆蓋的

`platform.yml` 的 `Linux ${{ matrix.backend }} window` job 分別在 **Xvfb（x11）** 與 **headless Sway（wayland）** 用軟體 Mesa 跑 `platform_smoke`；smoke 會等到第二個 frame 才關窗，成功時印出 `GPUI reached the second frame and quit after closing the window`。Windows job 則是 MSVC。Linux smoke 不測 input、DnD、IME 或 WSLg。[^9]

### 2.3 本機 WSLg 實測

用 scratch 的 probe（gpui 0.3.0、內嵌本專案的 `NotoSansTC-subset.ttf`、有 `on_window_should_close`、keybinding action、`on_mouse_down` 與 frame callback）實際跑：

- **Wayland**（`WAYLAND_DISPLAY=wayland-0`）：開啟、`compositor="Wayland"`、渲染第一／第二個 frame；GPU 是 `llvmpipe (LLVM 22.1.2, 256 bits) (Vulkan)`。滑鼠點擊有事件；鍵盤 `a` 觸發 action；`WM_CLOSE` 第一次被 hook 拒絕、第二次放行並結束。視窗 900×520、scale 1；有內嵌字型的標題行與缺字 fallback 行都正確畫出繁中。
- **X11**（unset `WAYLAND_DISPLAY`，`DISPLAY=:0`）：同樣開啟、渲染、選到 llvmpipe Vulkan；鍵盤 action 與滑鼠事件都有；關窗 hook 一樣是第一次拒絕、第二次放行。X11 視窗有原生標題列。**註**：本盤的 bash 每次有獨立 `/tmp`，X11 socket 在 `/mnt/wslg/.X11-unix/X0`，所以在同一 shell 先 link 到 `/tmp/.X11-unix` 才連得上；這是測試沙盒的 `/tmp` 隔離，不是 gpui 的 X11 失敗。
- **外殼**：Wayland log 明講 `Server-side decorations requested, but the Wayland server does not support them. Falling back to client-side decorations.`，所以該視窗沒有標題列；X11 有 WM 的標題列。GPUI 不會自己畫標題列。[實測＋原始碼][^29]
- **字型**：`add_fonts` 後 `all_font_names()` 有 `Noto Sans TC`；不指定字型的那行使用 `.SystemUIFont` 時 log 有 `failed to load font ... no font found`，但畫面仍以 glyph fallback 畫出字。Linux 的預設 UI font 對到 `IBM Plex Sans`，本機沒安裝它。[實測＋原始碼]
- `cx.activate(true)` 在 Linux 被忽略（log：`activate is not implemented on Linux`）；視窗照常出現。

### 2.4 已知的上游 open issues（未在本機重現）

- **Wayland 輸入**：[#159](https://github.com/zed-industries/gpui/issues/159)（keyboard modifiers 早於 keymap 初始化時 panic；鍵盤啟動器／resume 後）、[#205](https://github.com/zed-industries/gpui/issues/205)（compositor 多個 `wl_seat` 時 pointer／keyboard 全掉）、[#228](https://github.com/zed-industries/gpui/issues/228)（alt-tab 後 Alt 卡住）。
- **Wayland fractional scaling**：[#207](https://github.com/zed-industries/gpui/issues/207)（1.75x 時 `wl_surface` protocol error、視窗消失）、[#166](https://github.com/zed-industries/gpui/issues/166)（1.6x 下變糊）。GNOME CSD 相關還有 [#169](https://github.com/zed-industries/gpui/issues/169)（每次重啟寬度少 20px）。
- **硬體 GPU 渲染**：[#141](https://github.com/zed-industries/gpui/issues/141)（Intel Arc Pro B70 整窗透明、lavapipe 正常）、[#192](https://github.com/zed-industries/gpui/issues/192)（X11＋llvmpipe、Mesa 22 透明、GL 正常）。本機是 Mesa 26.2.4 的 llvmpipe，Wayland 與 X11 都正常；不能推論所有硬體/驅動都安全。
- **Wayland 剪貼簿**：[#91](https://github.com/zed-industries/gpui/issues/91)（Zed 在 Fedora/GNOME 某次後 copy 不再生效，重啟才恢復）。
- **X11 視窗位置**：[#153](https://github.com/zed-industries/gpui/issues/153)（`WindowOptions` 的位置被 WM 忽略，`WM_NORMAL_HINTS` 沒有 `USPosition/PPosition`）。[^10]

---

## 3. Windows 測試建置（ADR-0005）

### 3.1 官方支援的是 MSVC

官方文件要求 MSVC C++ Build Tools ＋ Windows SDK，並明說那些步驟「don't cover the GNU toolchain」；CI 的 Windows job 也是 MSVC。實際 renderer 是 D3D11、文字是 DirectWrite；DPI awareness 由 gpui 的 Windows manifest 設成 PerMonitorV2。[^11]

本專案現在是 `x86_64-pc-windows-gnu` 的 release 交叉建置（`cargo xtask windows`，[`xtask/src/main.rs`](../../xtask/src/main.rs)；spec §2.1），且這台機器沒有 Windows Rust 工具鏈（ADR-0005）。這兩者是本票最大的流程差異。

### 3.2 Shader：現行流程的硬缺口

`gpui_renderer_d3d11` 的 build script：

- target 是 Windows 時，release（非 debug assertions）會用 `fxc.exe` 編譯 HLSL；**在非 Windows host 上會直接 panic**，要求設 `GPUI_SHADERS_DIR` 指向含 `.cso` 的目錄。
- 非 Windows host 的 debug 建置則寫入空 placeholder，原始碼註解明言這種 binary **不能建立 D3D11 renderer**。

官方 Windows 文件也寫 release 需要 Windows SDK 的 `fxc.exe`、debug 建置不需要。[^12]

本機結果：

- `cargo check --target x86_64-pc-windows-gnu`（debug，GNU target）：**通過**。
- `cargo check --release --target x86_64-pc-windows-gnu`：在 `gpui_renderer_d3d11` build script 失敗，訊息就是「Release builds for Windows compile shaders with fxc.exe, which only runs on Windows. Set GPUI_SHADERS_DIR...」。
- Windows host 有 Windows SDK 的 `fxc.exe`（`10.0.28000.0` x64）。用 `\\wsl.localhost` 把 v0.3.0 的 `shaders.hlsl` 送到 `D:`，用 PowerShell 呼叫 `fxc` 產生 8 模組 × vertex/fragment 共 **16 個 `.cso`**，再以 `GPUI_SHADERS_DIR` 指回 WSL 的該目錄。
- `cargo build --release --target x86_64-pc-windows-gnu` **成功**；把 exe 複製到 Windows 執行後，log 顯示 `Using GPU: Intel(R) Iris(R) Xe Graphics`、`Created device with Direct3D 11.1 feature level`、視窗開啟並畫出兩個 frame。Windows host 上的滑鼠點擊與鍵盤 `a` action 都有觸發，兩次 `WM_CLOSE` 的關窗 hook 也正常。[實測]
- 這證明 **GNU 交叉流程在加入 Windows 端 shader 預編譯步驟後可用**；但這是上游不支援的 target，未來升級要自己驗。上游也有以 shader 內容 digest 命名的 precompiled D3D11 shader GitHub release；目前看到的是 2026-12-14 的 `shaders-d3d11-db270063d381`，不是 v0.3.0，若要走這條路要確認與 pin 的版本一致。[^13]

**結論**：從 WSL 用現有 GNU 工具鏈可以建置，但 **release 不行只靠 cargo**；需要 Windows 端工具（Windows SDK 的 `fxc.exe`，本機已有）或改用 Windows MSVC Rust（本機沒有）。這不是 Linux release gate（ADR-0005 說 Windows 壞掉不阻塞 Linux），但 v1.2 的效能 gate 是量在 Windows 測試建置上，所以不能默默失去它。

---

## 4. 視窗外殼

由 `WindowOptions`、`Window` API 與三個 backend 的實作確認：

| 能力 | 判定 | 備註 |
| --- | --- | --- |
| 單一視窗 | 可以；gpui 本身支援多視窗，app 只開一個 | 不是限制 |
| 設定標題 | `WindowOptions.titlebar.title` 初始值＋`Window::set_window_title`；Wayland／X11／Windows 都有 | [^29]；本機 Windows 與 X11 看得到標題列 |
| 攔截關窗（未存變更） | `Window::on_window_should_close(cx, ...) -> bool`；Wayland／X11／Windows 都實作 | [^29]；本機 WSLg Wayland、WSLg X11 與 Windows 都實測「第一次拒絕、第二次放行」 |
| 全螢幕 | `Window::toggle_fullscreen`／`is_fullscreen`；也支援以 `WindowBounds::Fullscreen` 開窗 | [^29]；本機未切換全螢幕 |
| 記住尺寸／最大化 | `Window::window_bounds()` 回 `WindowBounds::{Windowed,Maximized,Fullscreen}`，`is_maximized()` 可查；由 app 自己存 state | [^29]；目前 app 的視窗狀態只存寬高與最大化（[`src/settings/mod.rs`](../../src/settings/mod.rs)） |
| 記住位置 | **Wayland 拿不到位置**；X11 有 open issue（#153）；Windows 有完整 `WindowBounds` | [^29]＋[issue]；規格目前本來就不要求還原位置 |
| 視窗圖示 | `WindowOptions.icon` 文件明言 **X11 only**；Wayland 靠 `app_id`／桌面檔；Windows 從 exe 的 icon resource 載入，不是 `WindowOptions` | [^29]；本專案目前沒有設定視窗圖示，因此不算回歸 |
| 視窗裝飾 | 預設請求 server-side decorations；Wayland compositor 不支援時退回 client-side；**gpui 不自動畫標題列** | [^29]＋[實測]；要可見標題列就得自己畫 |
| 自訂標題列所需 | `WindowControlArea`、`start_window_move`、`window_control_area` 等都有 | [^29]；這是要另外做的 UI 工作 |

關窗流程的實作注意：`on_window_should_close` 是單一 callback、回傳 `bool`；要暫緩關窗就先回 `false` 並顯示自家的 ConfirmUnsaved modal，之後自己呼叫 `window.remove_window()`。**`App::quit()` 不經過這個 hook**，`on_app_quit` 也明言不能取消，所以 app 自己的「結束」入口也必須走同一個確認流程。[^14]

在 **沒有 server-side decorations 的 Wayland**（本機 WSLg）上，`on_window_should_close` 仍會收到關閉請求（由 WM／Windows host 發到 xdg_toplevel），但沒有可見的標題列給使用者拖曳或按 X。這個現象在 WSLg 的 Wayland 預設路徑上實測成立；X11 有原生標題列。[實測]

---

## 5. 桌面整合

### 5.1 檔案對話框：`rfd` 可以留

- `rfd` 是獨立 crate，不依賴 egui；目前 app 在背景 thread 呼叫 `rfd::FileDialog`（[`src/app/viewer.rs`](../../src/app/viewer.rs)），有 `add_filter`（開檔的影像 filter、另存的 JPEG／PNG filter）與 `set_directory`。遷到 gpui 不需要拿掉它。**[推論＋原始碼]**；本票沒有實際跑對話框。
- gpui 自己有跨平台的 `App::prompt_for_paths`／`prompt_for_new_path`：Linux 用 XDG portal（`ashpd`），Windows 用 `IFileOpenDialog`。但 `PathPromptOptions` 只有 files／directories／multiple／prompt，**沒有 filter**；Linux 缺 portal 時直接回錯誤，**沒有 zenity fallback**。[^15] 若要維持現有對話框行為，保留 `rfd` 比較省事；若未來想統一到 gpui，要先接受 filter 與 portal-only 的差異。

### 5.2 拖放、剪貼簿、焦點

- **DnD**：`div().on_drop::<ExternalPaths>(...)` 的事件在 Wayland（`wl_data_device`）、X11（XDND）、Windows（OLE drop target）都有實作；Wayland 端收到 `text/uri-list`。[^16] 本機沒有測跨 host 拖放（WSLg 的 Windows Explorer → Linux 視窗），所以「Wayland 原生可拖放」目前只有 toolkit 原始碼依據，尚不能當成 WSLg 的驗收結果。
- **剪貼簿**：`Platform::read_from_clipboard`／`write_to_clipboard`；Wayland（data-device／primary selection）、X11、Windows 都有實作，支援文字／圖片／檔案清單。[^17] 上游有 Wayland copy 偶發失效的 open issue（#91）；本機未測。
- **視窗焦點／失焦**：`Context::observe_window_activation`（window activation observer）在三個 backend 都有事件源；正好對應規格「視窗重新取得焦點後刷新目錄清單」。[^18]
- `App::activate` 在 Linux 上是 no-op（本機 log），與本專案需要的功能無關。

---

## 6. 文字、鍵盤與滑鼠

### 6.1 字型與 CJK

- `cx.text_system().add_fonts(Vec<Cow<[u8]>>)` 可在執行期加入內嵌字型；Linux 用 cosmic-text 的 fontdb（`FontSystem::new()`）與 font-kit 匹配系統字型，官方 Linux 文件另列 fontconfig 為系統依賴；Windows 用 DirectWrite 的 in-memory font file。`all_font_names()` 可列舉；本機兩個後端都看到 `Noto Sans TC`。[^19]
- 每個 `TextStyle` 有 `font_family` 與 `font_fallbacks`，`Font` 也有 `fallbacks`；GPUI 內建一組 fallback 家族順序（`.ZedMono`、`.ZedSans`、Helvetica、Segoe UI、Ubuntu、Adwaita Sans、Cantarell、Noto Sans、DejaVu Sans、Arial）。Linux 的 `.SystemUIFont` 對到 `IBM Plex Sans`；本機沒有安裝，出現「failed to load font」warning。**遷移後必須把 Noto Sans TC 註冊並指定為 UI family 或 fallback chain**，不能依賴預設字型。[^20]
- shaping 由 cosmic-text 0.19（內含 Harfrust）負責；per-glyph 的 font fallback 由 GPUI 的 renderer 做，cosmic-text 也處理 bidi／segmentation。本機用內嵌字型畫出「影像檢視器」與繁中行，沒有 tofu。[^21]
- 字級：`TextStyle.font_size` 可為 px 或 rem；`Window::set_rem_size` 與 `rems()` 可做全域字級縮放。規格的 12／14／16 可以由 app 設定；gpui 沒有內建的使用者字型設定畫面，也沒有 UI zoom 設定。[^22]

### 6.2 IME 與一般鍵盤輸入

- IME plumbing：Wayland 綁 `zwp_text_input_v3` 並處理 preedit／commit；X11 用 XIM；Windows 用 IMM（`ImmGetContext`）。文字欄位要實作 `EntityInputHandler`（`selected_text_range`／`marked_text_range`／`replace_text_in_range` 等）。[^23]
- 本專案目前的 UI **沒有自由文字欄位**；裁切數值是 egui `DragValue`，其餘主要是按鈕／選取。遷移後若要做可輸入的數值欄位，需要自己做（或引入 gpui-component 等元件庫）；gpui 核心沒有內建 TextInput widget。**一般拉丁鍵盤輸入／快捷鍵**不依賴 IME；本機在 WSLg Wayland、X11 與 Windows 上都用 keybinding action 驗到按鍵事件，三個環境也都用 `on_mouse_down` 驗到滑鼠點擊。
- 上游 IME 的 open issues（依地圖可接受）：[#218](https://github.com/zed-industries/gpui/issues/218)（Windows 輸入框失焦時無法取消 composition）、[#165](https://github.com/zed-industries/gpui/issues/165)（Windows IME 候選窗位置）、[#124](https://github.com/zed-industries/gpui/issues/124)（X11 XIM 出錯後不重連）、[#135](https://github.com/zed-industries/gpui/issues/135)（Windows 多段快捷鍵被 IME 攔截）。本機沒有 IME 可測。
- 快捷鍵與焦點：`cx.bind_keys`＋`actions!`＋`on_action`；action 沿 focus path 傳遞，keybinding 可用 key context 限定；global handler 只有在 focus path 沒人處理時才跑。沒有 egui 那種 `wants_keyboard_input` 的自動查詢，**全域快捷鍵要自己用 key context／handler 設計成在輸入欄位有焦點時停用**（現有 app 沒有文字欄位，遷移時仍要保留這個規則）。[^24]

### 6.3 滑鼠、游標、滾輪

- 滑鼠事件：`on_mouse_down`／`on_mouse_up`／`on_mouse_move`／`on_scroll`；`ScrollEvent` 的 delta 有 `Lines`／`Pixels` 兩種，能接慣性/精準滾輪；pinch 也有事件。本機 mouse down 成功（WSLg 兩個 backend、Windows）。
- 指標捕獲：`Window::capture_pointer(hitbox_id)` 會在按住期間把 move／up 路由到該 hitbox，mouse up 自動釋放；Windows 對自訂標題列有 `SetCapture`。Wayland 沒有讓 client 主動抓 pointer 的 API，所以「拖曳到視窗外」只能靠 compositor 的按鍵隱含抓取，不能保證；裁切框內拖曳／畫布內平移不受影響。[^25]（[推論]；本票未驗證拖出視窗）
- 游標：`CursorStyle` 有 Arrow／IBeam／Crosshair／grab/grabbing／resize 等，元素可設 cursor style；`Window::set_cursor_style` 也有。[^26]
- 滾輪縮放、拖曳平移、crop overlay 所需的滑鼠入口本身都有；這次只驗到按鍵與 mouse down，沒有跑完整拖曳手勢。

---

## 7. 無障礙與 fractional scaling（只記錄）

- **無障礙**：gpui 用 AccessKit（0.24）；官方文件說 macOS 原生、Windows UI Automation、Linux AT-SPI，Linux adapter 已接到 Wayland 與 X11。元素可設 `role`、`aria_label`、`aria_toggled` 等；也有 `on_a11y_action`。目前 open issue：#274（editable text 的 value／selection 尚未暴露）、#223（Linux accessible window frame 沒有 bounds、元素座標是 window-local）、#204（被裁掉的元素仍報 visible）、#501（release build 的 a11y debug 複製成本）。本專案原有承諾就不是完整螢幕閱讀器支援；不列 gate。[^27]
- **fractional scaling**：Wayland 在 compositor 提供 `wp_fractional_scale_v1` 時依 `preferred_scale` 設定 f32 scale；X11 用 `Xft.dpi`、可選 `GPUI_X11_SCALE_FACTOR`／RandR；Windows 的 manifest 是 PerMonitorV2，視窗用 `GetDpiForWindow`。[^28] 上游 #207／#166 的 protocol error／模糊仍在；本機 scale=1，未測 fractional。原規格已寫「best-effort、跨螢幕文字漂移是已知限制」，遷移後仍是限制，不是 gate。

---

## 8. 會否決遷移的缺口 vs 已知限制

### 8.1 會否決（若成立；目前狀態）

1. **WSLg 完全不能開窗、繪製或核心輸入壞掉** — 0.3.0 實測皆通過，因此不觸發；但這必須維持成 gate：每次升級 gpui 都要重跑 Wayland 與 X11 各一次。
2. **Windows 測試建置做不出來／不能跑** — 現行的 GNU release 流程**確實會失敗**，因為缺 shader 預編譯；但本機已用 Windows SDK fxc ＋ `GPUI_SHADERS_DIR` 證明可補救（可完整 link 並在 Windows 用 D3D11 跑）。在補上這個步驟之前，這是 v1.2 量測平台的硬缺口；補上後只剩「GNU 是上游不支援 target」的升級風險。
3. **原生 Wayland 核心輸入** — 上游 #159／#205／#228 是啟動 panic、多 seat 掉輸入、Alt 卡住等核心輸入問題；本機 WSLg（單 seat、一般啟動）沒有重現。地圖的「Linux（Wayland 原生與 X11）為主」使這些屬於 **需要 explicit accept 或在實作前再 smoke 的 gate risk**，不是 WSLg 的 blocker。
4. **原生硬體 GPU 渲染** — #141（Intel Arc 透明）、#192（X11 llvmpipe 透明）顯示部分硬體／驅動組合可能整窗空白；本機沒有硬體 GPU，不能證明原生 Linux＋硬體 GPU 的表現。若平台承諾包含那類機器，需實機 smoke；WSLg 的軟體路徑已過。
5. **視窗標題列（若列為必需）** — Wayland CSD fallback 下 gpui 不自動畫；本次 WSLg Wayland 實測就是沒有標題列。可以自己用 gpui 的 window control API 畫，但那是新增工作；如果驗收要求「任何 Wayland compositor 都有可拖曳／可關閉的標題列」，這要先解。

### 8.2 只是已知限制（可接受或需文件化）

- Wayland 無法還原視窗位置；X11 位置被 WM 忽略（#153）；GNOME CSD 下還原時寬度縮水（#169）。規格已只承諾還原尺寸／最大化。
- 視窗圖示只有 X11 的 `WindowOptions.icon`；Windows 用 exe icon resource；Wayland 用 `app_id`／桌面檔。本專案目前沒有設定視窗圖示，沒有回歸。
- Wayland 拖放：toolkit 有實作，但 WSLg 跨 host 未驗；原 spec 已接受「Wayland 不可拖放」作為舊限制，遷移後若有改善應再驗收，沒有改善也不阻塞。
- 剪貼簿上游 #91；IME #218／#165／#124／#135；a11y #274／#223／#204／#501；fractional scaling #207／#166。地圖已把 egui 時代的 IME／a11y／fractional scaling 當限制；就這些類別而言 gpui 沒有明顯更差，但新的上游 bug 要記錄。
- 沒有內建文字輸入 widget；本 app 現在沒有自由文字欄位，但 DragValue 的替代需要做。
- `rfd` 與 gpui 原生對話框二選一；保留 `rfd` 可保住 filter／zenity 行為。
- 建置／執行期依賴變多（見 §9）：Linux build 需要系統開發套件，runtime 需要 xkbcommon、xkbcommon-x11、xcb、Vulkan loader／driver 等；這與目前 spec §2.3「build 只靠 Cargo 與純 Rust 依賴」不符，要改文件與 CI 環境，但不是功能 gate。
- gpui 0.3.0 是 pre-1.0；升級要 pin、要重跑 smoke。

---

## 9. 對遷移決策的意義

1. **平台層可以遷**：Linux Wayland／X11 與 WSLg 的基本承諾在 0.3.0 都做得到；Wayland 的 DnD 在 toolkit 層有實作。不要把 egui 時代「winit 沒有 wl_data_device」的限制直接套到 gpui。
2. **先決定 Windows 測試建置策略，再排實作**：選項是（a）保留 GNU 交叉、在 `xtask windows` 加一步在 Windows 端跑 fxc（或保存匹配的 `.cso`）並設 `GPUI_SHADERS_DIR`；(b) 在 Windows 裝 MSVC Rust，改走官方支援路徑。前者維持 ADR-0005「不需要 Windows 端 Rust」，但依賴未支援的 GNU target；後者要多裝工具鏈，且偏離現有交付流程。v1.2 效能 gate 在 Windows 上，這個決策不能留到最後。
3. **保留 `rfd`**：gpui 內建 file chooser 沒有 filter、Linux 沒有 zenity fallback；用內建會改動規格已有的行為。若要用 gpui 內建，先改 spec。
4. **視窗外殼要明確 scope**：API 齊全，但 Wayland CSD 不會有現成標題列。接受與否要寫進驗收；若要自繪，使用 `WindowControlArea`／`start_window_move`，並把拖曳、最大化、關閉、雙擊最大化等行為做齊。
5. **焦點與關窗**：用 `observe_window_activation` 接目錄刷新；用 `on_window_should_close` 接 ConfirmUnsaved。`cx.quit()` 不經過 hook，自訂結束鍵／選單要自己繞回同一個 modal。本機已驗到 hook 的拒絕／放行。
6. **字型**：把 Noto Sans TC 以 `add_fonts` 註冊、指定為主要或 fallback family，不要依賴預設 `.SystemUIFont`；字級用 rem 或 px 實作設定。本機掉到 warning 但仍顯示，代表「能用」不等於「設定正確」。
7. **輸入**：一般按鍵／滑鼠／滾輪有 API 且有實測；IME 仍依賴 `EntityInputHandler`，留作已知限制。若要做數值輸入，先決定自寫 widget 或引入 gpui-component（後者是新依賴與版本風險）。
8. **依賴與環境**：更新 spec §2.3 與環境文件：build 需要 `pkg-config`、fontconfig／Wayland／xkbcommon／xcb／xkbcommon-x11 開發套件與 Vulkan loader（官方 Linux 文件列出的 apt 套件）；runtime 需 `libxcb`、`libxkbcommon`、`libxkbcommon-x11`、Vulkan／GL driver、fontconfig。`ldd` 的 gpui probe 直接連到 `libxcb`、`libxkbcommon`、`libxkbcommon-x11`。WSLg 目前裝得齊，換環境／CI 要記得補。[^30]
9. **驗收要補的 smoke**：native Wayland 與 X11 各一次開窗／鍵鼠／關窗；Wayland 標題列與視窗移動；在 WSLg 與 Windows 各跑一次 DnD／剪貼簿／IME；Windows release 建置（含 shader step）；硬體 GPU 的 renderer 驗證。上游 CI 已覆蓋 Xvfb／Sway 的第二個 frame，但沒有覆蓋上述多數項目。

---

## 10. 本票實際跑了什麼

**Linux（WSLg，no `/dev/dri`）**

- 在 `.worktrees/_scratch/wayfinder/gpui-platform/gpui-probe` 建最小 gpui 0.3.0 app；`cargo build`（Linux debug）成功。
- Wayland：`WAYLAND_DISPLAY=wayland-0` 執行，視窗 900×520、scale 1；log 有 `compositor="Wayland"`、`Selected GPU adapter: "llvmpipe (LLVM 22.1.2, 256 bits)" (Vulkan)`、兩個 frame、`Server-side decorations requested ... Falling back to client-side decorations`、`.SystemUIFont` 的 font warning、`window close requested` 兩次（第一次被拒、第二次關閉）。以 Windows PowerShell 擷取視窗並讀圖確認 CJK 與 layout。
- X11：`unset WAYLAND_DISPLAY; DISPLAY=:0`（在同一個 shell 把 `/mnt/wslg/.X11-unix/X0` link 到 `/tmp/.X11-unix`）後同樣成功；log 有 `compositor="X11"`、llvmpipe Vulkan、兩個 frame、關窗 hook。第一次未 link socket 時失敗（`failed to connect to X server ":0": Unknown connection error`），這是本盤每次 bash 有獨立 `/tmp` 的結果，不是 gpui 問題。
- 輸入：用 Windows 端 `WScript.Shell.AppActivate` 把 WSLg 視窗切到前景後送鍵；Wayland 與 X11 都觸發 `probe: key A action fired`。用 `mouse_event` 點擊視窗中心，兩個 backend 都觸發 `probe: left mouse down`。（只送 `SetForegroundWindow` 時 WSLg 視窗沒有真的取得前景，所以第一次鍵盤注入沒到 app；改用 `AppActivate` 後成功。）
- 視窗外殼：Wayland 視窗沒有標題列（CSD fallback）；X11 有 X11 標題列。

**Windows 測試建置（Windows 11 x64，Intel Iris Xe）**

- `cargo check --target x86_64-pc-windows-gnu`：通過（debug）。
- `cargo check --release --target x86_64-pc-windows-gnu`：`gpui_renderer_d3d11` build script panic（缺 fxc，未設 `GPUI_SHADERS_DIR`）。
- Windows SDK `fxc.exe` 10.0.28000.0：用 v0.3.0 的 `shaders.hlsl` 產 16 個 `.cso`；`GPUI_SHADERS_DIR` 指向它們後 `cargo build --release --target x86_64-pc-windows-gnu` **成功**（6m26s）。
- 把 exe 放上 Windows：log 顯示 `Using GPU: Intel(R) Iris(R) Xe Graphics`、`Created device with Direct3D 11.1 feature level`、視窗開啟、兩個 frame；PowerShell 擷圖確認有原生標題列與 CJK 內容；`on_mouse_down`、`key A` action 與兩次關窗 hook 都成功。

**沒有實際驗到的**

- 原生 Linux 桌面（GNOME／KDE／Sway）與硬體 GPU 的真實表現；fractional scaling、視窗位置還原、全螢幕切換。
- IME 輸入（沒有可用的 IME 測試環境）；文字輸入 widget。
- WSLg 的 DnD（Windows Explorer → Linux 視窗）與剪貼簿跨 host；`rfd` 對話框實際開關；無障礙與 AccessKit tree。
- Windows 的 debug（placeholder shader）binary 可執行性（原始碼已說不能建立 renderer，所以我們走 release）；MSVC 原生建置。

---

## 參考文獻

[^1]: [gpui_platform Cargo.toml](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/Cargo.toml#L17-L30)、[官方安裝文件的 feature 表](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/installation.md#L44-L52)。[原始碼／文件]
[^2]: [gpui_platform_linux Cargo.toml features](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/Cargo.toml#L14-L41)。[原始碼]
[^3]: [gpui_renderer_wgpu Cargo.toml](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_renderer_wgpu/Cargo.toml#L25-L49)（wgpu 31.0.1、cosmic-text 0.19.0、swash）；`cargo` 下載的 `cosmic-text 0.19.0` 依賴包含 `harfrust`（見本機 `Cargo.lock`）。[原始碼／依賴]
[^4]: [Windows platform crate](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/Cargo.toml#L17-L28)、[Windows 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/platforms/windows.md#L44-L58)。[原始碼／文件]
[^5]: [README 的 Pre-1.0 Status](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/README.md#L13-L17)、[crates.io gpui versions](https://crates.io/crates/gpui/versions)、[tag v0.3.0](https://github.com/zed-industries/gpui/tree/v0.3.0)。[文件／crates.io]
[^6]: [`select_backend`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/display_connection.rs#L29-L51)、[Linux 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/platforms/linux.md#L55-L66)。[原始碼／文件]
[^7]: [Wayland client 的 protocol imports（data_device、text-input、fractional_scale）](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/client.rs#L31-L77)、[`handle_drop`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/client.rs#L477-L492)、[clipboard](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/clipboard.rs#L1-L25)。X11：[XDND](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/client.rs#L934-L1002)、[scale factor](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/client.rs#L2626-L2690)。[原始碼]
[^8]: [Wayland AccessKit adapter](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/window.rs#L2307-L2320)、[X11 AccessKit adapter](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/window.rs#L2028-L2038)。[原始碼]
[^9]: [platform.yml](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/.github/workflows/platform.yml#L34-L79)、[linux-window-smoke.sh](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/.github/scripts/linux-window-smoke.sh)、[platform_smoke.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/examples/platform_smoke.rs)。[上游 CI]
[^10]: 上游 gpui open issues：#159、#205、#228、#207、#166、#169、#141、#192、#91、#153（連結見 §2.4）。[issue]
[^11]: [Windows 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/platforms/windows.md#L8-L58)、[platform.yml 的 MSVC job](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/.github/workflows/platform.yml#L67-L99)、[Windows manifest](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/resources/windows/gpui.manifest.xml#L15-L20)。[文件／原始碼]
[^12]: [gpui_renderer_d3d11/build.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_renderer_d3d11/build.rs#L25-L88)、[Windows 文件的 fxc 說明](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/platforms/windows.md#L50-L58)。[原始碼／文件]
[^13]: GitHub release [Precompiled D3D11 shaders（db270063d381）](https://github.com/zed-industries/gpui/releases/tag/shaders-d3d11-db270063d381)。[上游 release]
[^14]: [`Window::on_window_should_close`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7904-L7918)、[`Window::remove_window`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3038-L3041)、[`App::on_app_quit`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L3105-L3118)、[`App::quit`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L1456)。[原始碼]
[^15]: [`App::prompt_for_paths`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L2287-L2296)、[`PathPromptOptions`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L3161-L3175)、[Linux portal 實作（含缺 portal 的錯誤）](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/platform.rs#L818-L940)。[原始碼]
[^16]: [`on_drop`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/div.rs#L1270-L1282)、Wayland [`data_device` 綁定](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/client.rs#L686-L708)、X11 [XDND](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/client.rs#L934-L1002)、Windows [drop events](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/window.rs#L1218-L1308)。[原始碼]
[^17]: [`Platform::read_from_clipboard`／`write_to_clipboard`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L629-L642)、Wayland [write](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/client.rs#L1484-L1512)／[read](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/client.rs#L1514-L1545)、Windows [clipboard](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/clipboard.rs)。[原始碼]
[^18]: [`observe_window_activation`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/context.rs#L409-L424)、[Wayland 實作](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/window.rs#L2025-L2027)、[X11 實作](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/window.rs#L1738-L1740)、[Windows 實作](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/window.rs#L1000-L1002)。[原始碼]
[^19]: [`TextSystem::add_fonts`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/text_system.rs#L300-L310)、[Linux `CosmicTextSystem::new("IBM Plex Sans")`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/platform.rs#L125-L130)、Windows [in-memory font](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/direct_write.rs#L300-L320)。[原始碼]
[^20]: [TextStyle](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/style.rs#L438-L470)、[Font fallback 欄位](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/text_system.rs#L1249-L1266)、[預設 fallback 清單](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/text_system.rs#L258-L281)、[FontFallbacks](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/text_system/font_fallbacks.rs#L1-L21)。[原始碼]
[^21]: [`gpui_renderer_wgpu` 的 cosmic-text 依賴](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_renderer_wgpu/Cargo.toml#L25-L39)、[`shape_line`／`shape_text`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/text_system.rs#L781-L860)。[原始碼]
[^22]: [`TextStyle.font_size` 是 `AbsoluteLength`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/style.rs#L444-L453)、[`Window::set_rem_size`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3843-L3849)。[原始碼]
[^23]: [`EntityInputHandler`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L2563-L2630)、Wayland [text-input v3 preedit](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/client.rs#L2318-L2365)、[XIM handler](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/xim_handler.rs)、Windows [IME context](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/events.rs#L1513-L1540)。[原始碼]
[^24]: [Actions 文件（focus path、key context、dispatch order）](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/actions.md)；input example 的 key context [input.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/input.rs#L639-L645)。[文件／原始碼]
[^25]: [`capture_pointer`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L4128-L4147)、Windows [`SetCapture`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/events.rs#L485-L522)。[原始碼]
[^26]: [`CursorStyle`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L3244-L3285)。[原始碼]
[^27]: [Accessibility 文件的平台支援](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/app/accessibility.md#L109-L119)、[AccessKit 依賴](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/Cargo.toml#L61)；issues #274、#223、#204、#501。[文件／原始碼／issue]
[^28]: [Wayland fractional scale](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/window.rs#L1241-L1247)、[X11 scale](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/client.rs#L2626-L2690)、[Windows manifest](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/resources/windows/gpui.manifest.xml#L15-L20)、[`GetDpiForWindow`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/window.rs#L129-L140)。[原始碼]

[^29]: 視窗外殼相關原始碼：[`WindowOptions`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L2829-L2910)（`titlebar`、`window_bounds`、`window_decorations`、`icon`「X11 only」）、[`TitlebarOptions`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L3051-L3067)、[`WindowBounds`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L2984-L2999)、[`Window::set_window_title`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3736-L3739)、[`Window::on_window_should_close`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7904-L7918)、[`toggle_fullscreen`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7674-L7677)、[`window_bounds`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3181-L3183)、[`is_maximized`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3135-L3138)、[request_decorations 的 Server 預設](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L2035-L2037)、[`WindowControlArea`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L767)、[`start_window_move`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3696-L3698)、[Wayland close handling](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/window.rs#L1315-L1323)、[X11 close handling](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/x11/client.rs#L914-L921)、[Windows close handling](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/events.rs#L316-L327)、[Windows exe icon loading](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/platform.rs#L1741-L1756)。[原始碼]

[^30]: [Linux 系統依賴](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/platforms/linux.md#L20-L36)、[安裝需求](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/installation.md#L20-L28)；`ldd` 是本次 probe 的輸出。[文件／實測]
