# GPUI 的應用模型、事件迴圈與測試方式

- **研究票**：[kotone-mygo/image-viewer#32](https://github.com/kotone-mygo/image-viewer/issues/32)（地圖 [#28](https://github.com/kotone-mygo/image-viewer/issues/28)）
- **日期**：2026-12-15
- **版本基準**：`gpui 0.3.0`／`gpui_platform 0.3.0`（crates.io，2026-12-09）。上游 tag [`v0.3.0`](https://github.com/zed-industries/gpui/releases/tag/v0.3.0) = commit [`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`](https://github.com/zed-industries/gpui/commit/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9)（tag 日期 2026-12-09）。本文所有 gpui 事實都以此 commit 為準；連結都指向這個 commit 的檔案。
- **範圍**：回答 viewer 的應用模型／事件迴圈／測試方式，以及 `src/app/viewer.rs` 的立即模式 `ViewerApp` 如何接上它。不改產品程式碼。

## 方法與限制

實際做過：

1. 讀取研究票 #32、地圖 #28，以及本 repo 的 [`src/app/viewer.rs`](../../src/app/viewer.rs)、[`src/app/engine.rs`](../../src/app/engine.rs)、[`src/app/capture.rs`](../../src/app/capture.rs)、`tests/`、`docs/spec/v1.2.md` 與 `docs/acceptance-v1.2.md`。
2. 取得官方原始碼：`git clone --depth 1 --branch v0.3.0 https://github.com/zed-industries/gpui.git`，HEAD 為 `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`。
3. 下載 crates.io 的 `gpui-0.3.0.crate`（sha256 `92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c`）；其 `.cargo_vcs_info.json` 的 `sha1` 與 tag 相同，解包後的 `crates/gpui` 與 tag 原始碼相同（只有 cargo 打包產生的檔案差異）。
4. 逐段閱讀 `gpui 0.3.0` 的 `docs/src/concepts/`、`crates/gpui/src/`、`crates/gpui/examples/`、`crates/gpui/tests/`、`crates/gpui_platform*/`、`RELEASE_NOTES.md` 與 `rust-toolchain.toml`。

沒有做：沒有編譯或執行 gpui，沒有跑 headless renderer／WSLg／Windows 實測，也沒有做 prototype。下面所有 gpui 事實都是原始碼靜態閱讀；專案內的 close/wake 接法與介面形狀是**未編譯的候選模式**。`crates.io` 版本、tag commit 與 crate 內 commit 三者的對應是本票直接核對過的。

版本敏感度：0.3.0 是 gpui 搬出 Zed 主 repo 後的第一個獨立版本（[官方公告](https://zed.dev/blog/gpui-own-repository)）；tag 內的 `RELEASE_NOTES.md` 的 Unreleased 段已列出下一版要改名 `gpui_macos`→`gpui_platform_macos`、`gpui_wgpu`→`gpui_renderer_wgpu` 等 breaking change（[RELEASE_NOTES](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/RELEASE_NOTES.md#L37-L40)）。因此後續應 pin exact `=0.3.0`（及 lockfile），不要跟 main 浮動。

---

## 0. 結論摘要

| 題目 | 結論 | 關鍵證據 |
| --- | --- | --- |
| 啟動與生命週期 | `gpui_platform::application().run(|cx| ...)`；在 startup callback 內 `cx.open_window(...)` 開一個 root `Entity`（實作 `Render`）；窗口由 root view 與子 Entity 組成 | [quick-start](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/quick-start.md)、[`App::run`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L317) |
| 單一視窗 | gpui 沒有單視窗模式或窗口數上限；「只有一個主視窗」是 app 層規則。`WindowKind::Dialog` 是另一個含自身 root view 的原生窗口，不等於 in-window modal | [`WindowKind`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L3067-L3092)、[`App::windows`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L1714) |
| 關窗 | `window.on_window_should_close(cx, ...)` 是同步 bool 否決；回 false 可留下窗口，之後由 app 在確認後 `window.remove_window()`。`on_app_quit` 不能取消退出，且 quit callback 最多等 200 ms | [`on_window_should_close`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7905)、[`remove_window`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3039)、[`SHUTDOWN_TIMEOUT`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L85) |
| 狀態與事件 | `App` 是 `RefCell`，entity `update` 有獨占借用；重入讀寫同一 entity 或雙重借用會 panic。observe/subscribe 的效果延後到最外層 update 結束後執行 | [Contexts／Entities 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)、[`double_lease_panic`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/entity_map.rs#L309-L311) |
| 動作與焦點 | 19 個 Command 可一一變成 gpui Action；keybinding 用 key context predicate 表達 modal/crop 的輸入閘門（例如 `Viewer && !Modal`）。焦點是每窗口一個，action 沿 focus path 分派 | [Actions](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/actions.md)、[Focus](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/focus.md)、[context predicate](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/keymap/context.rs#L168-L282) |
| 非同步與 debounce | 用 background executor 與 `timer()`；目前 per-frame 的 `poll_engine`／`request_repaint_after` 改為「背景喚醒 + 一次性 timer task」。**不要**把 25/50/200 ms 的輪詢迴圈搬過來 | [`BackgroundExecutor::timer`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/executor.rs#L200)、[Async 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md) |
| modal／dialog | gpui 沒有內建 modal、overlay 管理器或 focus trap；`ManagedView` 只是 marker trait。overlay 用 `deferred()` + `.occlude()` 自建；原生檔案對話框是 async oneshot，需 await | [`ManagedView`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L739-L746)、[`deferred`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/deferred.rs#L6-L17)、[`prompt_for_paths`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L2289) |
| 測試 | `TestAppContext` + `VisualTestContext` 可模擬鍵盤、滑鼠、resize、關窗與假時鐘（scroll 等可由 `simulate_event`）；`HeadlessAppContext` 可做真實 rendering 的 headless 截圖（0.3.0 的 `current_headless_renderer()` 只在 Linux/macOS 有實作，Windows 回 `None`）。沒有內建 golden snapshot 框架 | [Testing 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/testing.md)、[`HeadlessAppContext`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/headless_app_context.rs#L38-L195)、[`current_headless_renderer`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs#L107-L128) |

---

## 1. 啟動、Window 與 Entity 生命週期

### 1.1 啟動

- 入口是 `Application::run`：callback 只拿到 `&mut App`，跑完後平台事件迴圈繼續執行（[app.rs:317](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L317)）。`Application` 也提供 `with_quit_mode`、`with_assets`、`with_http_client` 等設定（[app.rs:296](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L296)）。
- 實際開窗是 `App::open_window(WindowOptions, |window, cx| Entity<V>) -> Task<Result<WindowHandle<V>>>`，是 async task；文件明言 drop pending task 會取消開窗，完成後 drop 不會關窗（[app.rs:1768-1782](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L1768-L1782)）。`Application::run` 本身回傳 `()`，沒有回來報告開窗錯誤的 Result。
- root view 是 `Entity<T>`，`T: Render`；`Render::render(&mut self, &mut Window, &mut Context<Self>)` 每幀從狀態產生 element tree。子元件可為其他 Entity；`cx.new` 建構 entity（[Entities 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)、[Views 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/views-elements.md)）。
- 繪製是 demand-driven：來源只有在 window 被 invalidate、有 next-frame callback、`needs_present`、高頻輸入或 scene animation 等需求時才有 frame demand（[window.rs:2256-2320](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L2256-L2320)）。改變 entity 狀態後要 `cx.notify()` 才會 invalidate（[`App::notify`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L3444)）。這正是 spec §3.8/§5.2「靜止不重繪」可以依靠的機制，但前提是 app 不要自己留下持續的 animation 或 timer→notify 迴圈。

對照現況：`ViewerApp::new` 內拿到 `eframe::CreationContext`、安裝字型、取 wgpu adapter 限制、以 `ctx.request_repaint()` 當 wake（[`src/app/viewer.rs:291-414`](../../src/app/viewer.rs#L291-L414)）。這些初始化可拆成「平台/setup」與「app state」兩段；wgpu adapter 的 max texture 讀取要由 rendering 那張票決定 gpui 的等價來源（本票不回答）。

### 1.2 Window 能力與對應

- `WindowOptions` 包含 initial bounds、titlebar、最小尺寸、裝飾、icon、是否 resizable、app id 等（[platform.rs:2829-2914](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L2829-L2914)）。
- `Window` 有 `bounds()`、`viewport_size()`、`set_window_title()`、`toggle_fullscreen()`、`is_window_active()`；`remove_window()` 讓 App 收掉該窗口（[window.rs:3026-3039](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3026-L3039)、[3541](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3541)、[3618](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3618)、[3737](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3737)、[7675](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7675)）。視窗幾何的實際量測（最大化、Wayland 無位置、DPI）留給 platform 票。
- gpui 支援任意多窗口（`App::windows()`；官方 `window.rs` 範例同時開多個 [window kind](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/window.rs)）。沒有單視窗上限；要符合本專案單主視窗，應用程式在 startup 只呼叫一次 `open_window`，modal 不用新窗口。
- 若用 `WindowKind::Dialog`，它是原生子視窗，「blocks interaction with its parent until closed」（[platform.rs:3091-3092](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L3091-L3092)），但仍有自己的 root view、焦點與平台外觀；不符 spec §5 的「modal sheet、不是浮動視窗」（[`docs/spec/v1.2.md:936`](../spec/v1.2.md)）。

### 1.3 關窗攔截與 app 結束

- 攔截 API 是 `Window::on_window_should_close(&self, cx: &App, f: impl Fn(&mut Window, &mut App) -> bool)`；回傳 false 表示不要關（[window.rs:7905-7914](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7905-L7914)）。callback 是同步的，不能 `.await`；小的 config/state 同步寫入可以，但慢的工作不能靠它等待；它必須在當下決定留或不留。
- 這個 callback 綁在 platform window 的關閉事件上（Linux/Wayland 與 Windows 實作都是 `on_should_close` callback；[wayland window.rs:2049](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_linux/src/linux/wayland/window.rs#L2049)、[Windows events.rs:319](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform_windows/src/events.rs#L319)）。`Window::remove_window()` 是 app 自己設定 `removed = true` 的路徑；App 在 update 收尾時清理窗口（[app.rs:3561-3589](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L3561-L3589)）。所以建議流程是：native close → should_close 檢查 → 乾淨就存檔後回 true；dirty/busy 就回 false、開確認、之後確認完成再 `remove_window()`。不要把 `remove_window()` 當成 second chance 的 veto。
- `QuitMode` 有三種：`Default`（非 macOS 等於 `LastWindowClosed`）、`LastWindowClosed`、`Explicit`（[app.rs:529-540](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L529-L540)）。本專案 Linux/Windows 要沿用「關掉最後視窗就結束」可直接用預設或明設 `LastWindowClosed`。`cx.quit()` 向平台要求退出（[app.rs:1456](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L1456)）。
- `on_window_closed` 在窗口已不可存取之後才呼叫，傳 `WindowId`（[app.rs:3132](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L3132)）。`on_app_quit` 的 callback **不能取消退出**，而且 quit handler 的 future 只被 poll 到 `SHUTDOWN_TIMEOUT`（200 ms）為止（[app.rs:85](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L85)、[app.rs:1376-1420](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L1376-L1420)、[`on_app_quit`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L3107)）。因此 `config.toml`／`state.toml` 的關窗落地要在 close handler 同步完成；`on_app_quit` 只能做最後保險，不能拿來 await 慢工作。

未編譯的接法示意（API 形狀；沒有在本票編譯）：

```rust
let view = cx.open_window(options, |window, cx| {
    let view = cx.new(|cx| ViewerApp::new(window, cx, /* ... */));
    window.on_window_should_close(cx, {
        let view = view.downgrade();
        move |window, cx| {
            view.update(cx, |app, cx| app.on_should_close(window, cx))
                .unwrap_or(true) // entity 已不在了就讓它關
        }
    });
    view
})
.detach_and_log_err(cx);
```

對應目前 `handle_close_request`（[`viewer.rs:1173-1205`](../../src/app/viewer.rs#L1173-L1205)）的狀態：`Settings`/`Help` 開啟時關窗是「關 modal 並 cancel close」；`ConfirmOverwrite` 開啟時記 `pending_close`；`busy()` 時記 `pending_close`；dirty 時開 `ConfirmUnsaved(Close)`。這些都可以保留成 state machine 的一部分，只是把 `CancelClose` 改成 should_close callback 回 false、把 `Close` command 改成 `window.remove_window()`。

目前 `run() -> i32` 在 `eframe::run_native` 失敗時印訊息並回 1（[`viewer.rs:4186-4236`](../../src/app/viewer.rs#L4186-L4236)）；gpui 的 `Application::run` 回 `()`，`open_window` 的錯誤在 `Task<Result<...>>` 裡。要在移植後保留「無法啟動」的退出碼／訊息，需要自行記錄 startup 失敗（例如失敗時印訊息後結束流程），不能期待 `run` 回傳 Result。本票未定案這條細節。

### 1.4 視窗關閉時的狀態與 Engine 生命週期

- `Engine` 擁有多條由 `std::thread::Builder` 啟動、沒有 join 的 worker；`Engine::shutdown()` 只是 `decode::bump_cancel()`（[`engine.rs:391-405`](../../src/app/engine.rs#L391-L405)）。現行 `finish_close` 會在發 `Close` 前呼叫 `engine.shutdown()` 並存 config/window state（[`viewer.rs:1140-1160`](../../src/app/viewer.rs#L1140-L1160)）。
- gpui 移植時這個順序要保留：先在 window 仍在時做 save/停止 worker，再讓窗口關閉。若把 Engine 放在 root view 裡，root 會隨窗口一起 drop；要確保 async save 完成前窗口還沒關。若需要「窗口關了但仍做收尾」，把 app 級狀態放在 `Application::run` callback 建立的 entity（由 `on_app_quit` 或窗口關閉後仍持有的 handle 保持存活），不要讓 root view 成為唯一 owner。這是候選模式，尚未驗證 gpui 的 drop 時序對 restart/quit 的影響。
- gpui 的 `Window` callback 若捕獲 root 的強 handle 會延長 root 壽命（窗口 callback 由 Window 持有）；長期 task 與 observer 應使用 `WeakEntity`／弱 handle，避免 reference cycle。Entities 文件明講強 handle cycle 會讓兩個 entity 都不被釋放（[Entities 的 WeakEntity 段](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)）。
- **panic**：gpui 的 task/executor 路徑沒有替 app callback 做 recovery；我在 production executor 路徑找不到 `catch_unwind`，測試 harness 才有（[test.rs:78](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/test.rs#L78)）。所以解碼器既有的 `catch_unwind`（[`engine.rs:946`](../../src/app/engine.rs#L946) 等）不能因為換 UI 就拿掉；UI thread 的 panic 仍會 unwind app 的執行緒。gpui 文件也提醒 blocking I/O／同步運算會擋住 foreground thread（[Async 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md)）。

---

## 2. Context、借用、事件訂閱、Action／Keybinding／Focus／文字輸入

### 2.1 Context 與借用規則

- `App` 是 root context；`Context<T>` 是更新／`render` 某個 entity 時拿到的 context，deref 成 `App`；`Window` **不是** context，若 callback 需要 window，通常簽名是 `(&mut Window, &mut Context<T>)` 或 `(&mut Window, &mut App)`（[Contexts 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/contexts.md)）。
- `App` 內部是 `RefCell<App>`；重入 borrow 會 panic，錯誤訊息會列出 attempted kind 與既有 borrow 的位置（[app.rs:92-115](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L92-L115)）。進行 entity 的 `update` 時，也不能經由同一個 handle 再 `read`／`update` 同一個 entity；`EntityMap` 的 lease 有時直接 `panic!("cannot {operation} {entity_type} while it is already being updated")`（[entity_map.rs:309-311](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/entity_map.rs#L309-L311)、文件說明同樣提到**即使繞經另一個 entity 再回來**也不行）。目前的 `ViewerApp` 是 immediate mode，方法彼此直接 `&mut self`；搬成 entity 後，原本「在 update 中順手讀另一個 handle」的寫法都要改成在 update 外先讀／傳值，或在同一次 update 內走內部 helper。
- `cx.update(cx, ...)` 的 closure 內要使用參數傳入的內層 `cx`，外層 `cx` 已被借用（[Contexts 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/contexts.md)）。`Window`／`Context` 的 borrow 不能跨 `.await`；跨 await 要用 `AsyncApp`／`AsyncWindowContext`（[Contexts 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/contexts.md)）。
- `cx.notify()` 是重新繪製的觸發點；`update` 內的 mutation 本身不會 notify（[Entities 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)）。觀察者／訂閱者的 callback 都排到最外層 update 結束後才跑（[app.rs:2393-2435](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L2393-L2435)；[Entities 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)）。這和目前 `poll_engine` 在同一幀內「先處理、再繪製」的順序不同；移植後要把「收到事件 → 更新 state → notify」當成一個 effect cycle，不能假設 observer 會同步在中間跑。

### 2.2 事件訂閱與 entity 關聯

- `cx.observe(&other, |this, other, cx| ...)` 在別的 entity `notify` 時跑；`cx.subscribe(&other, |this, event, cx| ...)` 在別的 entity `emit::<Event>` 時跑。兩者都回傳 `Subscription`；drop 就取消，`.detach()` 則不保留 handle（[Entities 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)）。`Subscription` 應存在 root 的欄位或以 detach 明確表示生命週期；不然每次重繪都註冊會累積。
- 需要 window 的 observer 有 `cx.observe_window_bounds(window, ...)`、`cx.observe_window_activation(window, ...)`、`observe_window_visibility` 等（[context.rs:397-455](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/context.rs#L397-L455)）。目前 `ViewerApp::ui` 每幀讀 `viewport().focused` 與 `max_rect()` 的寫法，可改成 window activation/bounds observer 加上 timer debounce；observer callback 的簽名有 `&mut Window`，可在其中 schedule。
- 檔案拖放是 element 的 file-drop listeners（`on_drop`／`on_file_drop_exit`，[div.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/div.rs#L1053-L1090)）；Wayland 的可用性留給 platform 票。現行 `handle_drop` 的「modal/crop 中忽略、Wayland 顯示警告、只取第一個非目錄」可在新的 drop handler 原樣保留。

### 2.3 Focus 與 action 分派

- 一個 window 同時最多一個 focused element；`FocusHandle` 是 identity，`focus_handle.is_focused(window)` 可在 paint 時查詢，`window.focus(&handle, cx)`／`handle.focus(window, cx)` 移動焦點，`.track_focus(&handle)` 把 handle 掛到 element 上（[Focus 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/focus.md)）。沒有 focused element 時，key dispatch 從 window root 開始；但只有 focus path 上的 key context 會參與 binding 比對，因此 root 仍要有可被比對的 context（見下）。
- actions 是 typed command（`actions!` 或 `#[derive(Action)]`）；`.on_action(handler)` 在 element 的 focus path 上；`App::on_action` 是全域 fallback，只在 bubble 階段且沒有其他 handler 時跑（[Actions 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/actions.md)、[app.rs:3014](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L3014)）。element handler 用 `cx.listener` 取得 `&mut EntityState`、event、`&mut Window`、`&mut Context`（[Views 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/views-elements.md)）。capture 由 root 往下、bubble 由 focused 往上；bubble handler 預設 stop propagation，可用 `cx.propagate()` 放行（[Actions 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/actions.md)）。
- `cx.bind_keys([KeyBinding::new("ctrl-o", Open, Some("Viewer && !Modal && !Crop"))])` 的第三個參數是 key context predicate；context 由 focus path 上的元素以 `.key_context(...)` 收集，支援 `&&`、`||`、`!`、`>` 與 `key == value`（[keymap/context.rs:168-282](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/keymap/context.rs#L168-L282)）。這比目前每幀 `ctx.input_mut(|i| i.consume_key(...))` 更適合表達「modal/crop 開啟時快捷鍵全部停用」；但 binding 只有 focus path 有對應 context 才會 match，沒有焦點時要確保 root 也算在 path 內。
- 現行 `shortcut_command` 的 19 個動作（[`src/core/command.rs`](../../src/core/command.rs) 的 `Command::ALL`）可各自對應一個 gpui Action；`Command::enabled(CommandContext)`（spec §5.6 的單一 enablement matrix）仍是最終判斷，action handler 必須先呼叫它（或由 UI state 的 `mode()` 控制）。現行 `handle_keys` 的 gate（[`viewer.rs:1457-1534`](../../src/app/viewer.rs#L1457-L1534)）與 `command_ctx`（[`viewer.rs:537-581`](../../src/app/viewer.rs#L537-L581)）可以保留在 state 層，只是改由 action 觸發而非每幀 consume。
- 目前 modal/crop 的鍵盤 gate 可直接表達成 key contexts：root 掛 `"Viewer"`，modal 掛 `"Modal"`，crop 掛 `"Crop"`，一般快捷鍵綁 `Some("Viewer && !Modal && !Crop")`；Esc 另綁 `Some("Viewer")` 並由單一 handler 依 §5.6 的優先序處理（現行基準是 `handle_escape`，[`viewer.rs:1536-1572`](../../src/app/viewer.rs#L1536-L1572)）。這是候選設計，未逐鍵驗證。
- 現行程式有裸鍵 `f`/`r`/`c`/`space`/`=`/`1`/`?` 等；gpui 的 keybinding 支援這些寫法，但 `Shift+R`、`?`、`ctrl-,` 等 punctuation/layout 的實際 `KeyBinding` 字串要以 0.3.0 的 parser 與目標平台鍵盤佈局測試；本票沒有編譯或測試這些 binding。

### 2.4 文字輸入

- gpui core **沒有**現成可重用的 text input widget；官方 `examples/input.rs` 自己定義 `TextInput`、實作 `EntityInputHandler`（UTF-16 range、selection、marked range、IME、剪貼簿），在 custom element 的 paint 中 `window.handle_input(bounds, ElementInputHandler::new(...), cx)` 註冊（[input.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/input.rs)）。`EntityInputHandler` trait 的方法清單在 [input.rs:26-116](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/input.rs#L26-L116)。
- 現行 ViewerApp 沒有 `egui::TextEdit` 自由文字欄位；設定頁有 `DragValue`（裁切座標，可打字）、`ComboBox`、checkbox（[`viewer.rs:2105-2240`](../../src/app/viewer.rs#L2105-L2240)、[`viewer.rs:3243-3454`](../../src/app/viewer.rs#L3243-L3454)）。gpui core 目前沒有 DragValue／ComboBox／checkbox／button 等現成元件，0.3.0 workspace 也沒有官方 widget crate；這些都是要自建的 element，裁切座標若要保留鍵盤打字，就必須實作一個數值輸入元件（用 `EntityInputHandler`）。
- IME 的品質與 Wayland/Windows 行為留給 platform 票；但「一般鍵盤輸入不能壞」的介面契約是 `EntityInputHandler` 的 UTF-16 index、selection 與 `window.notify_text_input_changed` 流程。若 settings/help 未來需要文字輸入或以 gpui 的 element 自行繪製，這部分成本要預留。

---

## 3. 非同步、Timer、`std::sync::mpsc` Worker 轉接與避免 Busy-Poll

### 3.1 gpui 的 executor 與 task 生命週期

- `ctx.background_spawn(...)`／`BackgroundExecutor::spawn` 把 `Send + 'static` future 放到背景 executor；`ctx.spawn(...)` 把 future 放到 foreground（UI thread），closure 拿到 `WeakEntity<T>` 與 `AsyncApp`；需要 window 時用 `ctx.spawn_in(window, ...)` 得到 `AsyncWindowContext`（[Async 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md)、[`BackgroundExecutor::spawn`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/executor.rs#L120)）。
- task 一旦 spawn 就開始跑；`Task` 是 handle，drop 只在到下一個 `.await` 點取消，**已進行的同步運算不會被打斷**；`.detach()` 放棄 handle；`.detach_and_log_err` 給 `Task<Result<...>>`（[Async 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md)）。長期儲存 `Task` 在 entity 欄位是讓 entity 生命週期控制工作的方式；要用 weak handle 回寫 UI。
- 同步阻塞在 foreground 會讓 UI 停住；阻塞工作若直接 `background_spawn`，也請留意 executor thread 的佔用與取消語意（[Async 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md)）。目前 Engine 的 worker 是自己開的 std threads，並已有 `catch_unwind`；這部分不需要搬進 gpui executor，維持 worker 邊界反而更容易保留 spec 的預算與取消。

### 3.2 Timer 與 debounce

- `cx.background_executor().timer(duration)` 回傳 `Task<()>`；`.await` 不阻塞 UI（[Async 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md)、[`timer`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/executor.rs#L200)）。production 的 timer 由 platform dispatcher 的 `dispatch_after` 實作（[platform_scheduler.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform_scheduler.rs)）。
- 用 `cx.background_executor().now()` 取代 `std::time::Instant::now()` 來記錄 deadline 與 throttle（[executor.rs:192](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/executor.rs#L192)）。否則測試的 `advance_clock` 只會動 executor 的時鐘，卻不會動 `std::time::Instant`，debounce 與狀態 TTL 就不可測、會依賴 wall clock。現行 ViewerApp 的所有 `Instant`（[`viewer.rs:69-71`](../../src/app/viewer.rs#L69-L71) 等）在移植時都應視為要換 clock 的欄位。
- 現行 `request_repaint`（[`viewer.rs:3689-3745`](../../src/app/viewer.rs#L3689-L3745)）用 `request_repaint_after` 定期叫醒自己去檢查 deadline；在 gpui 應改成「設 deadline 時就排一個一次性 timer task」。原本的輪詢週期與對應做法：

| 現行 | 移植後 |
| --- | --- |
| resize debounce 100 ms（`resize_at`） | `observe_window_bounds`＋一次性 timer；新尺寸取代舊 timer |
| config debounce 500 ms | 單一 pending timer／generation；到期才通知 file write；關窗同步 flush |
| state debounce 1 s | 同上；到期用 `save_state`，關窗 flush；不要在每次換圖時寫 |
| status TTL 5 s | 一次性 timer 在 `until` 清狀態；新 status 取代舊 timer |
| focus rescan 500 ms + 60 s 節流 | `observe_window_activation` 後排 timer；用 executor clock 節流 |
| view retry 150 ms／render debounce 100 ms／thumb retry 500 ms | 以 request id／generation 加一次性 timer；舊的回調 no-op |
| animation 16 ms／frame delay | 只在播放中排對應 frame 的 timer 或 `window.request_animation_frame`；停止播放就不排 |
| loading 33 ms、dialog/saving 50 ms、status 200 ms、fade 16 ms 的 `request_repaint_after` | 改成 worker event／prompt completion 喚醒；只有真的需要動畫的 loading/fade 才排 frame，且結束即停 |

注意：`request_animation_frame` 本身會製造 frame demand；只在真正有動畫時呼叫（[window.rs:3389](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3389)）。`window.on_next_frame` 是 frame 後的郵箱，會 schedule frame（[window.rs:3369](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3369)）；不要拿它做輪詢。

測試時 `advance_clock` 可推進 executor timer；`TestAppContext::run_until_parked()` 會先跑可執行的 task，但不推進時間（[Testing 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/testing.md#use-executor-timers)）。因此「修改 → debounce 到期」的測試要用 executor timer，不要 `std::thread::sleep`。

### 3.3 轉接 Engine 的 `std::sync::mpsc`

現行 Engine 的 event channel 是 `std::sync::mpsc::Receiver`；worker 每送一個 event 透過 `EventSink::send` 呼叫 wake closure，現時 closure 是 `ctx.request_repaint()`（[`engine.rs:167-182`](../../src/app/engine.rs#L167-L182)、[`viewer.rs:394-397`](../../src/app/viewer.rs#L394-L397)）；UI 每幀 `engine.poll()` 最多 drain 64 個事件（[`viewer.rs:583-592`](../../src/app/viewer.rs#L583-L592)）。worker 自己不懂 gpui，這正好可以保持 Engine 不變。

最直接的轉接候選（未編譯）：

```rust
// 在 root view 建構時
let (wake_tx, wake_rx) = async_channel::unbounded::<()>();
engine.set_wake(move || {
    let _ = wake_tx.try_send(());
});

cx.spawn(async move |this, cx| {
    while wake_rx.recv().await.is_ok() {
        this.update(cx, |app, cx| {
            if app.poll_engine(cx) { // poll_engine 搬進 ViewerApp 的 state update
                cx.notify();
            }
        })
        .ok();
    }
})
.detach();
```

這個 pattern 的關鍵：

- wake 由 worker thread 發出，所以是 `Send + Sync` 的 async-channel sender；`try_send` 是非阻塞的。channel 必須是 unbounded（或另有滿載對策），否則 wake 丟掉會讓 UI 永久睡著。`EventSink::send` 先送 event 再 wake，因此 wake 排在事件之後；UI 被喚醒後 `engine.poll()` 可讀到事件。若 poll 上限 64 而仍有事件，因為每個 event 各自有一次 wake，佇列中仍有後續通知；不要改成「只 wake 一次」而沒有實作補償。
- 不要在 UI thread 對 std mpsc 做 blocking `recv()`；也不要在 gpui 的 executor thread 上無限 blocking 等 std channel。若必須保留 std mpsc，應由一個專用 bridge thread 阻塞接收再送到 async channel／foreground task，且 bridge thread 的結束由 channel 關閉控制。
- 這個 foreground task 會長期 pending；在 gpui 測試裡，若它一直 await 一個非 gpui scheduler 控制的 channel，`run_until_parked` 會因無法 parking 而 panic，需 `allow_parking()` 或在測試替換成可控制的 fake source（[Testing 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/testing.md)、[`allow_parking`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/executor.rs#L239)）。這是把現行 Engine 接進 gpui 測試時最容易被忽略的一點；建議另留測試 seam，不要讓每個 UI 測試都必須 spawn 真正的 Engine 執行緒。
- 舊 wake closure 捕獲 egui `Context` clone；新的 closure 捕獲 async-channel sender。關閉時呼叫 `engine.shutdown()`、丟掉 task／receiver，讓 listener task 結束。`Engine` 沒有 `Drop` 實作（只找得到 `shutdown`），所以不要假設 drop engine 會停 worker。

上游的 `examples/toggle_headless.rs` 用 25 毫秒 timer 輪詢一個 `std::sync::mpsc::Receiver`（[toggle_headless.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/toggle_headless.rs)）；那是 CLI 範例的簡化寫法，**不要**照搬到 ViewerApp：它每 25 ms 叫醒 UI，即使完全靜止，會直接違反 spec §3.8 的「沒有動畫、載入與 debounce 時不得連續重繪」與 acceptance 的靜止 CPU gate。

滿足「靜止不重繪」的最小條件（來源推論，不是實測）：

1. 沒有 `window.request_animation_frame`／`on_next_frame` 的迴圈；
2. 沒有常駐 timer 週期性 `notify`（status、loading、dialog、config/state 檢查都改成 exact deadline）；
3. 背景 event 只在真的改變可視狀態時 `cx.notify()`；
4. view 的 `render` 本身不建立需要持續繪製的 demand。

實際是否 GPU/CPU 符合 gate，仍需在 Windows 測試建置量測（見 §5、spec v1.2 §8）。

---

## 4. Modal、Dialog Receiver 與 Pending Action

### 4.1 gpui 0.3.0 有什麼、沒有什麼

- 沒有內建 modal/overlay 管理、focus trap 或 stacked dialog host。`ManagedView` 只是 `Focusable + EventEmitter<DismissEvent> + Render` 的 marker trait，註解說它是「Modal, Popover, Menu 等由別的 view 管生命週期的 view」；`DismissEvent` 也只是通知（[window.rs:739-746](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L739-L746)）。誰來追蹤 modal、誰把背景設成不可互動，都是 app 的責任。
- overlay 的 primitive 是 `deferred(child)`：保留 layout，但延後到所有 ancestors 之後才 paint，並可用 priority 排序（[deferred.rs:6-17](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/deferred.rs#L6-L17)）。背景遮罩與 modal 本身可用絕對定位／`deferred` 畫在最上層；`anchored()` 是避免超出 window 的 popover 定位，不是 modal 系統。
- 點擊攔截可用 `.occlude()`／`occlude_mouse()`：擋掉 hitbox 後面元素的所有滑鼠互動（[div.rs:1293-1301](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/div.rs#L1293-L1301)）。但 `.occlude()` 不會阻止鍵盤 tab 走到背景 focusable；focus trap 要自己做。
- 原生檔案對話框是 async：`App::prompt_for_paths(PathPromptOptions) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>>` 與 `prompt_for_new_path(dir, suggested_name) -> oneshot::Receiver<Result<Option<PathBuf>>>`（[app.rs:2289-2312](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L2284-L2313)）。`PathPromptOptions` 只有 files/directories/multiple/prompt，**沒有副檔名 filter**（[platform.rs:3163-3172](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform.rs#L3163-L3172)）。現行 `rfd` 的 Open 對話框有 image filter；Save 也有 JPEG/PNG filter。要不要接受 gpui 的簡化 picker、或用 async channel 保留 `rfd`，是 platform/product 的取捨，本票只指出差異。
- `Window::prompt(level, message, detail, answers, cx)` 是平台原生 alert，可自訂按鈕文字，回傳 clicked index 的 oneshot（[window.rs:7702-7737](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L7702-L7737)）。它不能做 settings/help 這種含控制項的 sheet；用於 ConfirmUnsaved/ConfirmOverwrite 會是原生對話框而不是 spec 的 in-window sheet，且按鈕/外觀由平台決定。建議 **settings/help/confirm 留在 window 內 overlay**；不建議用平台 prompt 取代，除非後續決策明確接受外觀差異。
- 使用 `prompt_for_new_path` 時，選出路徑後的寫入仍由 app 自己 `start_saving`；`rfd` 作為 blocking call 若保留，應在獨立 thread 執行後透過 async channel 回 foreground，而不是每幀 try_recv。

### 4.2 候選表示法

建議先保留現有 `Modal` enum（[`viewer.rs:89-97`](../../src/app/viewer.rs#L89-L97)）的語意，但拆成資料與呈現：

1. **狀態留在 root view**：`modal: Option<ModalState>`；`ModalState` 只放純資料（如 `ConfirmUnsaved(PendingAction)`、`ConfirmOverwrite { target, encode }`），settings/help 的臨時狀態若變複雜再搬 entity。root 的 `render` 依 `mode()` 畫 backdrop + modal；鍵盤 gate 用 key contexts；關閉時還原焦點。這是最小搬遷、最容易逐條對照 state machine 的做法。
2. **用 `ManagedView` entity 包 settings/help**：`SettingsModal: Focusable + EventEmitter<DismissEvent> + Render`；root 持有 `Option<Entity<SettingsModal>>`，並 `cx.subscribe(&modal, |root, _: &DismissEvent, cx| { ... })`。entity 持有自己的 focus handle、輸入暫存與選單狀態，關閉時發 `DismissEvent`；root 決定何時真的清掉。這能縮小 root 的欄位與 `render`，但 root 與 modal 之間的 callback 需避免強 handle 循環，且 modal 的「結果」（例如 settings 變更）應以 event/parent 方法回傳，而不是共享 root 強引用。
3. **pending action**：留在 root 狀態裡（例如 `pending_action: Option<PendingAction>` 與 `pending_close: bool`），不要用 closure 捕獲「稍後要做的事」。async Save As 完成時，foreground task 以 weak entity 回寫 `saving`／`pending_action`，再依狀態執行 `execute_action`／`finish_close`。現行 `PendingAction` enum 已經很小（[`viewer.rs:58-62`](../../src/app/viewer.rs#L58-L62)），不需重設計。若 modal 是獨立 entity，pending action 仍由 root 持有；modal 只回報「Save/Discard/Cancel」。

### 4.3 Focus trap 的實作要點（gpui 沒內建）

必須自己保證 spec §5 的「開啟時畫布與其他指令不可互動」：

- modal 開啟時把焦點 `window.focus(&modal_focus, cx)`；關閉前記住先前 focus handle，關閉時還原；若 modal 被移除而焦點還在它上面，需處理 focus-lost。
- backdrop 用 `deferred` 畫在最上層並 `.occlude()`；背景元素不能被命中。鍵盤快捷鍵用 key context 排除 modal 狀態；modal 自己處理 Esc。
- Tab 的 `window.focus_next(cx)`／`focus_prev(cx)` 只在 rendered frame 的 tab stops 間移動（[window.rs:3098-3118](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3098-L3118)），背景控制項仍是 tab stop 時就會跑出 modal。要嘛 modal 開啟時把背景設成非 focusable／不加入 tab stops，要嘛在 modal context 攔截 Tab 並自行循環（或背景用 `tab_stop(false)`）。這不是既有 API 的自動行為。
- gpui 有 `cx.on_focus`／`on_blur`／`on_focus_lost` 等 focus listener（[Focus 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/focus.md)），但它們是通知，不是 focus trap；不要假設 `on_focus_lost` 會阻止焦點離開。`Window::focus_lost_restore_target` 是給「element 被移除」的復原點（[window.rs:3052-3058](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3052-L3058)），不是 modal 管理。

---

## 5. 測試、Headless、截圖與現有 Acceptance 的接法

### 5.1 可用設施

| 設施 | 能做什麼 | 限制 |
| --- | --- | --- |
| `#[gpui::test]` + `TestAppContext` | deterministic scheduler、多個 app context、entity/async 測試；`run_until_parked`、`advance_clock`、seed；`cx.new`／`update`／`read_with` | 不直接 `read(cx)`，要用 `read_with`；等外部 I/O 的 task 要 `allow_parking`；沒有 rendered pixels |
| `VisualTestContext` | 在 `TestAppContext` 開的窗口上模擬 `simulate_keystrokes`／`simulate_input`／`simulate_click`／`simulate_mouse_move`／`simulate_resize`／`simulate_close`、`dispatch_action`、`window_title`、`draw` | 使用 `TestPlatform` 的 mocked window，沒有實際 GPU 輸出（[test_context.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/test_context.rs#L887-L1123)） |
| `TestApp` + `TestAppWindow` | 較乾淨的同步 API；開 window、entity/input 模擬、`draw`、假時鐘 | 同樣是 `TestPlatform`；`TestAppWindow::title()` 目前是 TODO 回 `None`（[test_app.rs:379-386](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/test_app.rs#L379-L386)） |
| `HeadlessAppContext` | 可注入真的 `PlatformTextSystem` 與 renderer factory；`capture_screenshot` 回 `RgbaImage`；有 `update_window`、`advance_clock`、`allow_parking` | 0.3.0 沒有 VisualTestContext 那套輸入模擬 helper；沒有 renderer 時 `render_to_image` 會 bail；沒有 golden/diff 框架 |
| `VisualTestAppContext` | macOS 真實 Metal rendering + 截圖；macOS only | 不適用本專案 Linux／Windows 承諾（`app.rs` 只在 macOS 匯出，[app.rs:45-46](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app.rs#L43-L47)） |

測試文件也明講：`simulate_*` 是模擬 GPUI 內部輸入，**不測試原生輸入或螢幕閱讀器**（[Testing 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/testing.md)）。`VisualTestContext::simulate_close` 呼叫的是 should-close handler 並回傳 bool，不是完整平台關窗流程（[test_context.rs:1123-1148](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/app/test_context.rs#L1123-L1148)）。

### 5.2 截圖與 snapshot

- `Window::render_to_image()` 只在 `cfg(any(test, feature = "test-support"))` 存在（[window.rs:3550-3557](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/window.rs#L3550-L3557)）；`HeadlessAppContext::capture_screenshot` 需要 renderer factory，Linux 是 `WgpuHeadlessRenderer`，macOS 是 Metal；Windows 在 0.3.0 的 `current_headless_renderer()` 回 `None`（[gpui_platform.rs:107-128](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs#L107-L128)）。`HeadlessAppContext::with_platform` 的 renderer factory 若回 `Ok(None)`，截圖會是 `render_to_image not available`（[test/window.rs:727-736](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/platform/test/window.rs#L727-L736)）。
- 官方提供的是擷取 API，不是 snapshot/golden testing 框架；沒有自動的 baseline、diff 或 tolerance。像素比較與 baseline 存放要自己寫。也要注意 headless renderer 需要 `test-support`（或 bench-support）feature，這和 shipping app 的 feature 集要分開，不能把 `test-support` 帶進 release binary。
- 目前 `cargo shot` 是 debug-only `capture` 模組，靠 egui 的 `ctx.request_screenshot`（[`capture.rs:146-168`](../../src/app/capture.rs#L146-L168)）在 draw 後取 viewport 圖。這個機制沒有 gpui 的等價物；若保留 `cargo shot` 的角色，Linux 可用 HeadlessAppContext + WgpuHeadlessRenderer 重做，但會變成「另一個 headless app context」而不是真正 WSLg 視窗截圖；Windows 的 `scripts/win.sh shot` 是 OS 端視窗截圖，不依賴 egui，理論上可繼續使用但要由實作票驗證。WSLg 的真實視窗畫面與 compositor 行為仍只能人工看。

### 5.3 與現有測試、acceptance 的接法

- 目前 repository 的 integration tests 只有 `tests/engine.rs`、`tests/decoders.rs`、`tests/cli.rs`；UI 沒有 integration test。`src/app/viewer.rs` 有 11 個純函式單元測試（fit zoom、crop geometry、名稱截斷等），`capture.rs` 另有小測試。這些在 gpui 移植後都可以原樣保留；只要 Engine 不變，engine/decoder/cli 測試不受影響。
- 既有 acceptance 的「手動 smoke + `cargo shot` + Windows 資源監視器」仍然要靠真平台：Windows 的 CPU／RSS／磁碟 gate、真實 IME、原生檔案對話框、WSLg 的 Wayland/X11 輸入與視覺，都不在 `TestPlatform` 的模擬範圍。gpui 的 headless 截圖（若在 Linux/lavapipe 可行）只能補上部分視覺回歸，不能取代 Windows 實機量測；lavapipe 是否支援 wgpu headless renderer 本票沒有實測。
- 可在 gpui 測試中新增的 value：用假時鐘驗證 config/state debounce、status TTL、focus rescan 節流；用 key context/simulate_keystrokes 驗證 Esc 優先序與 modal/crop 停用快捷鍵；用 `simulate_close` 驗證 dirty/busy 時回 false 與 modal；用 fake prompt 回應驗證 pending action；用 root view 的 render 次數（自設 counter）與 clock 驗證靜止時不重繪（本票沒有找到現成公開 frame counter，需自設或讀 perf log）。
- 若要讓以上測試不依賴真 Engine，最好像下面的模式先分層（見 §7），用 fake event source／prompt backend／clock；否則測試的 `run_until_parked` 會遇上長期 pending 的 wake listener，需 `allow_parking` 且可能涉及真檔案與解碼時間，讓測試慢又不穩。
- 文字輸入若沒有自建 widget，就沒有可測的 `EntityInputHandler`；`simulate_input` 可測 GPUI 事件，但真實 IME、組字、剪貼簿與平台焦點依賴手動驗證。

---

## 6. 三個最大的移植風險（依影響排序）

1. **事件迴圈與工作生命週期的再設計**：現行 `ViewerApp` 是「每幀輪詢 engine/dialog/status/config + request_repaint_after」的模型；gpui 是 demand-driven frame + task executor。最可能會出錯的是：把 25/50/200 ms 週期輪詢搬過來（直接破壞靜止不重繪與 CPU gate）、wake 訊號遺失（worker 事件到了但 UI 沒醒）、timer 被取代後沒有取消舊 deadline（舊事件執行在錯誤狀態）、或 `Task` 沒有持有而被 drop。這是三者中影響最大、也最難用單元測試一次抓到的部分。
   - 具體風險：`std::sync::mpsc` 的 wake 經 async channel 轉接的次序與飽和語意；`run_until_parked` 的 parking；close/save/confirm 現在需要 async 但不能在 should-close callback await；`on_app_quit` 只有 200 ms。這些都需要在 prototype/實作前先定案。

2. **立即模式 UI 表面要重寫，gpui core 只給 primitive**：沒有 modal host、focus trap、text input、button/combo/checkbox/numeric field 的官方 widget。settings/help 的遮罩與焦點、crop 的數值輸入與拖曳、19 個指令的鍵盤與滑鼠入口、焦點與 Esc 優先序，都要在新的 element tree 重建。`ViewerApp::draw*` 目前 4,000 多行中大量依賴 egui 的 `Window`/`Ui`/`Response`/`Painter` 行為（例如 `ui.max_rect()`、`Response::dragged_by`、`ComboBox`、`DragValue`），不是換幾個 API 就能等價；這是最花時間的部分，也是行為回歸最容易藏在的地方。
   - 特別是 spec §5 要求 settings/help 是 modal sheet、不接受浮動視窗，而 gpui 沒有現成的 focus trap；若只用 deferred 畫 backdrop 而不處理 Tab/focus 與 key context，鍵盤可跑到背景或快捷鍵仍觸發。

3. **所有權、借用與 Engine 生命週期**：`ViewerApp` 同時擁有 Engine、worker wake、各種 receiver、圖片資源與 UI 狀態；gpui 把它變成 entity 後，update 的獨占借用、observer 延後效果、weak handle、subscription/task 欄位都會改變可寫的程式碼形狀。重入讀寫同一 entity 會 panic；Engine 沒有 `Drop`，只有 `shutdown()`；窗口關閉會 drop root，async 收尾 task 與 pending action 需要正確的 owner；`on_window_should_close` 的同步 veto 與 async save 也要接好。解碼 panic 必須繼續在 Engine 的 worker 邊界內被 `catch_unwind` 接住，不能漏到 UI thread。

另外的橫向風險是 **版本敏感 API**：0.3.0 是獨立 repo 的第一版、pre-1.0、發佈僅數日；已在 Unreleased 列出下一版 crate rename（見 §方法），所以版本 pin 是必要條件而非最佳實務。專案的 Rust 1.100 與 `gpui 0.3.0` 的 `rust-toolchain.toml` 相同（[toolchain](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/rust-toolchain.toml)），但 README 明說 gpui 不保證 MSRV、跟最新 stable；不能把這當成永久相容承諾。

---

## 7. 給後續架構決策的候選模式

以下不是 API 清單，而是可以放進實作票的切法。依「風險先驗證」排序：

### 模式 A：單一 root `Entity<ViewerApp>`，事件驅動的立即模式（最小搬遷）

保留目前的狀態機欄位與 `Render` 之外的大多數純邏輯；`ViewerApp` 仍是唯一 owner，`Render` 把當下的 state 畫成 gpui element tree，action/click handlers 直接 mutate 並 `cx.notify()`。Engine/dialog 改用 §3 的 wake + timer。優點是與現況最像、最快能跑；缺點是 `render` 與 state 仍纏在一起、UI 測試需要真的 drive entity，且 root 的單一 update 內容易不小心重入借用。

適合先做一個 prototype 或第一階段的垂直切片，不適合當最終結構。

### 模式 B：UI-agnostic state machine + thin gpui shell（推薦）

把現在已經有的 `UiMode`、`CommandContext`、`Command::enabled` 與 modal/pending/crop/debounce 的決策抽成一個不依賴 gpui 的 `ViewerModel`（可只是一個 struct + methods，不必成為獨立 crate）。輸入是「訊息」：`EngineEvents(Vec<Event>)`、`TimerFired(TimerId)`、`Command(Command)`、`ModalResult(...)`、`SaveFinished(Result<...>)`、`WindowBounds(...)`、`WindowActivated` 等；輸出是「效果」：`Notify`、`Schedule(TimerId, Duration)`、`SaveConfig`、`StartSave`、`OpenPrompt`、`CloseWindow` 等。gpui shell 只做 adapter：

- 持有 Engine、prompt task、timer Task、window observer、focus handle；
- 把訊息送進 model，依效果執行 side effect、`cx.notify()`、更新焦點；
- 用 weak entity 回寫 async 結果；
- 以 root 的 render counter 與假時鐘測試「不重繪 / debounce / Esc 優先序 / pending action」。

這直接回答地圖的未定問題「是否要抽 UI-agnostic view model」：**值得抽，但邊界放在 app UI 層，不必更動 Engine／View render 契約**。現有的純函式測試與 `Command` enablement 已經證明這條界線有價值。

### 模式 C：Entity 分工，但不要一開始就拆得細

在模式 B 成立後，才把有獨立 async 生命週期的部分抽成 entity：例如 `EngineBridge`（擁有 Engine、wake listener Task，透過 event/observe 通知 root）、`SettingsModal`／`HelpModal`（`ManagedView` 風格，自己持有 focus/scroll/表單狀態）、或未來的 thumbnail 快取。每個 entity 的 task/subscription 由自己持有，跨 entity 關係用 `WeakEntity`，退出時明確 cancel/shutdown。不要在第一步把 4,000 行的 immediate-mode 狀態全拆成小 entities；那會同時增加借用與訂閱問題，讓除錯更難。

### 模式 D：Command/Action 表與 key context，而不是在 render 裡讀輸入

建一張由現有 `Command::ALL` 產生的 action 表：一個 gpui Action 對應一個 Command（或帶 `Command` 資料的 action），handler 只有一個入口 `execute(Command)`，先檢查 `Command::enabled(command_ctx)`。key binding 的 context 表達狀態：`Viewer && !Modal && !Crop`、`Viewer && Modal`、`Viewer && Crop` 等；Esc 與 crop Enter 等特殊鍵依狀態在單一 handler 內處理。所有滑鼠按鈕也呼叫同一 `execute(Command)`，避免鍵盤／滑鼠兩套 enablement 邏輯漂移；這保住 spec 的「每個鍵盤動作都有滑鼠入口」。Action 只是進入點，不必取代 `Command` 這個現有契約。

### 模式 E：Task/Subscriptions 作為明確的 owner 欄位

若某個 work 需要能被取代（debounce、file prompt、儲存），把 `Task` 存在 state 欄位並在重新觸發時 drop 舊的；若需要跨整個 app，存 subscription；用完 `.detach()` 時要有註解說明。這能把目前的 bool/Instant 欄位（`config_dirty_at`、`resize_at`、`dialog`、`saving` 等）轉成可觀測的生命週期，避免「timer 已排但 state 已換」的 race。`Instant` 改用 executor clock。

### 模式 F：測試 seam 優於真實 Engine

在模型外提供可替換的 `EventSource`（真 Engine / fake queue）、`PromptBackend`（gpui platform prompt / fake responses）、`Clock`（executor clock / 假時鐘）。這讓大多數 UI 測試可以在 `TestApp`／`VisualTestContext` 上同步驅動，不需 worker threads；真正的 Engine integration 測試仍留在現有 `tests/engine.rs`。`HeadlessAppContext` 截圖另成一個 Linux-only 的視覺測試層，不塞進每個行為測試。

---

## 8. 尚未確定／需要後續 evidence 的事項

- 本票**沒有編譯** gpui 0.3.0，也沒有在 WSLg 上跑 gpui；特別是 lavapipe 能否支撐 `WgpuHeadlessRenderer`、`gpui_platform` 的 Linux feature 選擇、字型設定，需由 prototype/platform 票實測。
- `on_window_should_close` callback 內用 weak entity 更新 root state 的實際借用是否安全、以及 close 過程中 async save 完成後呼叫 `window.remove_window()` 的時序，本票只有 API／原始碼研究，沒有跑過。
- gpui 的 platform path prompt 是否能在 WSLg 的 portal 環境顯示、是否接受現有 filter 需求，要與 `rfd` 的取捨一起由 platform/product 決定；Windows 的 headless renderer 在 0.3.0 確定沒有，但 Windows 測試視窗的真實截圖是否能沿用 script，需實作驗證。
- `KeyBinding` 對 punctuation（`,`, `?`, `=`）與 modifier 的實際解析、以及 modal/crop 的 key context 是否能完整覆蓋現有 19 個快捷鍵，未編譯測試。
- 現行 `capture` 的 `cargo shot` 等價物與 acceptance 的視覺 baseline 要怎麼落地（headless 截圖 vs OS 截圖 vs 人工）是 rendering 票的下游問題；本票只確認 gpui 沒有現成 snapshot 框架。
- `on_app_quit` 200 ms 上限與目前 `finish_close` 的同步存檔能否完全保留，以及若 Engine worker 仍活躍時 `window.remove_window()` → app quit 的 thread 清理順序，未實測。

---

## 參考來源（全部在 `gpui 0.3.0` commit `531fd5d`）

- 版本／repo：[crates.io gpui 0.3.0](https://crates.io/crates/gpui/0.3.0)、[gpui_platform 0.3.0](https://crates.io/crates/gpui_platform/0.3.0)、[v0.3.0 tag](https://github.com/zed-industries/gpui/releases/tag/v0.3.0)、[GPUI Has Its Own Repository](https://zed.dev/blog/gpui-own-repository)。
- 官方文件：[Quick Start](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/quick-start.md)、[Entities](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/entities.md)、[Contexts](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/contexts.md)、[Views and Elements](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/views-elements.md)、[Focus](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/focus.md)、[Actions](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/actions.md)、[Async](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/async.md)、[Testing](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/testing.md)。
- 範例：[on_window_close_quit.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/on_window_close_quit.rs)、[window.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/window.rs)、[input.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/input.rs)、[testing.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/testing.rs)、[toggle_headless.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/toggle_headless.rs)。
- 本專案對照：[`src/app/viewer.rs`](../../src/app/viewer.rs)、[`src/app/engine.rs`](../../src/app/engine.rs)、[`src/app/capture.rs`](../../src/app/capture.rs)、[`docs/spec/v1.2.md`](../spec/v1.2.md)、[`docs/acceptance-v1.2.md`](../acceptance-v1.2.md)、[`docs/agents/environment.md`](../agents/environment.md)。
