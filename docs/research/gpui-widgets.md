# GPUI 的 widget／component 生態與本專案需求

- **研究票**：[kotone-mygo/image-viewer#33](https://github.com/kotone-mygo/image-viewer/issues/33)（地圖 [#28](https://github.com/kotone-mygo/image-viewer/issues/28)）
- **日期**：2026-12-15
- **分支**：`research/gpui-widgets`
- **版本基準**：
  - 官方 `gpui 0.3.0`／`gpui_platform 0.3.0`：tag `v0.3.0` = commit [`531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`](https://github.com/zed-industries/gpui/commit/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9)（2026-12-09；crates.io 0.3.0 的 `.cargo_vcs_info.json` 也是這個 commit）。
  - 官方 `main`：commit [`bcf01c850af39599443207298e9d4623d6863056`](https://github.com/zed-industries/gpui/commit/bcf01c850af39599443207298e9d4623d6863056)（2026-12-14T18:50Z）。可供查詢，但比 `v0.3.0` 多 160 個 commit，仍不是 crates.io release。
  - GPUI Kit 1.0.0（`gpui-kit`／`gpui-base`／`gpui-component`／`gpui-kit-assets`）：tag `v1.0.0` = commit [`9c586e3a6ee147841a75aed97a33dcc8f47a870f`](https://github.com/longbridge/gpui-kit/commit/9c586e3a6ee147841a75aed97a33dcc8f47a870f)（2026-12-14）。
- **範圍**：回答 widget／component 套件怎麼選，對照本專案目前的需求；不決定 gpui 要用 0.3.0 還是 main（那是票 #31 與 map 的版本決策），不改產品程式碼。

## 方法與限制

實際做過：

1. 讀票 #33、map #28、`AGENTS.md`、`docs/agents/environment.md`、`docs/agents/subagents.md`，以及 spec §1.3、§2.4、§4.6、§5.1、§5.6–§5.10，v1.1／v1.2 的 UI delta，`src/app/viewer.rs` 與 `src/ui/theme.rs`、`src/ui/strings.rs`。也讀了票 #29–#32 的已完成研究（platform／rendering／deps／app-model）作為版本與平台事實的背景。
2. 以 crates.io API 查詢套件 metadata、versions、owners 與 dependencies；以 `q=gpui` 搜尋的 2,119 筆結果過濾出 UI kit／engine 候選，另外下載指定版本的 `.crate` 原始碼（`gpui-kit 1.0.0`、`gpui-base 1.0.0`、`gpui-component 1.0.0`、`gpui-kit-assets 1.0.0`、`gpui-pre 0.3.16`、`bezel 0.3.0`、`bezel-ui 0.3.0`、`ely-core 0.2.0`、`gpui-form 0.13.0`、`gpui-deck 0.0.4`、`arc-ui 0.4.0`、`gpui-cupertino 0.0.1` 等）並讀 manifest／README／原始碼。
3. 下載官方 gpui `v0.3.0` 與 `main` 的 GitHub tarball，讀 `crates/`、`docs/`、`examples/`、`RELEASE_NOTES.md`，並用 GitHub compare API 查 `v0.3.0...main`。
4. 在 scratch 建立只含依賴的 crate，對四種組合執行 `cargo tree --target x86_64-unknown-linux-gnu -e normal,build --prefix none`，統計去重後的 `name version` 數。這是依賴解析，不是編譯。
5. 用 GitHub API 查 repo metadata、tag、license、owner 與 `crates/ui` 的 manifest。

**沒有做**：沒有編譯或執行任何 gpui／GPUI Kit 程式；沒有跑 headless 測試或截圖；沒有在 WSLg 開窗；沒有做 prototype；沒有量測編譯時間、binary 大小或效能。套件自己的測試／README 我只讀過，沒有重跑。以下若未標「（推論）」者，都是查到的原始碼、metadata 或本票實際執行的查詢結果。

---

## 0. 結論摘要

| 問題 | 短答 |
| --- | --- |
| 官方 gpui 有沒有 widget 套件？ | 沒有。官方 0.3.0 與今天的 main 都只有 engine、平台、renderer、macros、utility crates；上游 `examples/` 是最接近 widget 巡禮的程式碼（例如 918 行的 `input.rs`），但不是可重用套件。 |
| 哪個第三方套件最直接？ | 在本次調查中，唯一「廣泛、仍在維護、明確相容官方 `gpui 0.3.0`」的是一整套 GPUI Kit 1.0.0（原 Longbridge `gpui-component`，現分 `gpui-kit`／`gpui-component`／`gpui-base`）。其他多數 kit 綁 gpui fork 或 snapshot，不是官方引擎。 |
| 套件覆蓋本專案哪些控制項？ | 官方核心＋GPUI Kit 覆蓋 toolbar／按鈕、「更多」選單、modal／設定頁、checkbox、combo box、滾動清單、狀態列、banner、progress、overlay、焦點鎖定與無障礙語意；**兩個 GPUI Kit 層都沒有拖曳式數值欄位**，這一項無論選哪條路都要自建或改寫。 |
| 會不會強迫設計系統？ | `gpui-component` 是完整的 styled 設計系統，主題可改色／字級／圓角，但元件結構與間距仍由它決定；`gpui-base` 是官方文件明言的「自己擁有 design system」路徑，預設不加任何樣式。本專案的深色、短標籤、字級與字型可以透過 theme／自有元素控制，但若用 styled 層就無法完全不受它的視覺規則影響。 |
| 焦點、無障礙、headless 測試？ | 官方 gpui 0.3.0 已有 AccessKit 的 role／name／state／action API，平台 adapter 也有；但 core 沒有 focus trap。`gpui-base` 有 `FocusTrapElement` 與 Dialog 的焦點管理；`gpui-kit` 有 headless UI 測試輔助。官方 0.3.0 的 Windows 沒有 headless renderer；main 才新增 D3D11 headless renderer（#282）與視覺回歸工具。 |
| 成本？ | 相對「只加 gpui 0.3.0＋gpui_platform」（Linux 443 個去重套件），`gpui-kit` base-only 是 473（+30），`gpui-component` 是 511（+68），`gpui-kit` 預設是 519（+76）。沒有發現新的外部 C 系統函式庫（多一個 `inotify-sys` 的 FFI crate）；但編譯時間與 binary 大小未量。版本上 GPUI Kit 1.0.0 精確 pin `gpui =0.3.0`，不能直接跟官方 main。 |
| 建議方向？ | **mix：以官方 gpui 引擎為前提，取 `gpui-base` 作行為層，自己擁有呈現；不取 `gpui-component` 的 styled 層，也不換成 gpui fork／snapshot。** 前提是 map 決定 pin 官方 `0.3.0`；若堅持 pin 官方 main，`gpui-base`／GPUI Kit 1.0.0 目前不能用，需等上游或退回只用 gpui core 的自建層。 |

---

## 1. 官方 gpui 0.3.0／main 提供了什麼

### 1.1 官方 repo 的 crate 清單沒有 widget crate

`v0.3.0` 的 [`crates/`](https://github.com/zed-industries/gpui/tree/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates) 是 `gpui`、`gpui_macros`、`gpui_platform`、`gpui_platform_{apple,ios,linux,macos,web,windows}`、`gpui_renderer_{wgpu,d3d11}`、`gpui_scheduler`、`gpui_shared_string`、`gpui_util`、`http_client`、`refineable`、`sum_tree`、`bench_metrics`。這些是引擎、平台、繪製與工具，不是 button／dialog／combo／checkbox 的集合。main 多了不發佈的 `gpui_visual_tests`，仍沒有 widget crate。

官方 [`examples/`](https://github.com/zed-industries/gpui/tree/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples) 提供可直接參考的 primitive 用法：`input.rs`（918 行，完整的 `EntityInputHandler`、IME、selection）、`a11y.rs`、`popover.rs`、`list_example.rs`、`uniform_list.rs`、`data_table.rs`、`set_menus.rs`、`tab_stop.rs`。它們是 demonstration，沒有 API 穩定承諾，也不含設定頁、combo box、checkbox 或拖曳數值欄位這些應用層控制項。

### 1.2 無障礙（比 v1 的要求多）

官方 0.3.0 已經有 AccessKit 整合：[`docs/src/app/accessibility.md`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/app/accessibility.md)，以及 `div` 上的 `role()`、`aria_label()`、`aria_selected()`、`aria_expanded()`、`aria_numeric_value()`、`on_a11y_action()` 等 API（[`elements/div.rs`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/div.rs#L1356-L1560)）。文件明講 macOS、Windows、Linux（AT-SPI）都有 adapter，也明講 role 本身 **不會** 加鍵盤行為或管理 focus，需要應用自己給 `.tab_stop(true)` 與鍵盤處理。v1 spec §1.3 把螢幕閱讀器列為非目標；map #28 則說這類 egui 限制不是 gate、gpui 有改善就採用。也就是說：無障礙是 bonus，不是這個 widget 決策的必要條件。

### 1.3 core 沒有 modal／focus trap／widget 行為

- 沒有現成 button、checkbox、combo box、numeric input、modal host 或 focus trap。`deferred()`、`anchored()`、`.occlude()`、`tab_stop()`、key context 與 `FocusHandle` 是 primitive；focus trap 要自己寫（[`deferred.rs`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/deferred.rs)、[`div.rs`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/src/elements/div.rs#L1293-L1301)）。這與 app-model 票 #32 的結論一致；本票另外確認 0.3.0 有無障礙 API。
- 文字輸入要自己做 `EntityInputHandler`：官方 `input.rs` 是最好的起點，但那是 918 行、含編輯器級功能的範例，不是一個可選用的輸入元件。本專案目前只有四個 `DragValue`（裁切的 X／Y／W／H），沒有一般文字欄位；設定頁用的是 combo／checkbox（[`src/app/viewer.rs`](../../src/app/viewer.rs#L2150-L2186)、[`src/app/viewer.rs`](../../src/app/viewer.rs#L3243-L3395)）。

### 1.4 測試與 headless

- `TestAppContext`／`VisualTestContext` 可模擬輸入、焦點、resize、關窗與假時鐘；`HeadlessAppContext` 可做真實 render 與截圖。0.3.0 的 [`current_headless_renderer()`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs#L109-L128) 只有 macOS 與 Linux 分支，Windows 回 `None`。官方 main 的 [`#282`](https://github.com/zed-industries/gpui/pull/282) 新增 Windows D3D11 headless renderer；main 上另有 `gpui_visual_tests`（[`README`](https://github.com/zed-industries/gpui/blob/bcf01c850af39599443207298e9d4623d6863056/crates/gpui_visual_tests/README.md)），用真實 renderer 做 1x/1.25x/1.5x/2x 的跨平台 pixel catalog，但它 `publish = false`，不是 crates.io 套件。
- 沒有內建 golden snapshot 框架；比較與 baseline 要自己接。這些是「有截圖 API、不是 UI 測試套件」。

### 1.5 0.3.0 與 main 的關係

[`compare v0.3.0...main`](https://github.com/zed-industries/gpui/compare/v0.3.0...main) 在 2026-12-15 是 160 個 commit；main 的 workspace version 仍是 `0.3.0`，所以要 main 就得用 git rev 或 patch，不是 crates.io 版本。和 widget 決策直接相關的是 Windows headless（#282）；另有 `smol` 依賴移除等 breaking 變更。任何 pin `gpui =0.3.0` 的套件都不會自動跟上這些。

### 1.6 不能拿 Zed 自己的 UI crate

Zed 應用 repo 的 `crates/ui` 是 **GPL-3.0-or-later**（[`crates/ui/Cargo.toml`](https://github.com/zed-industries/zed/blob/635c316ad0416d98d06e4d6f2262bb8b85fc6e43/crates/ui/Cargo.toml)），沒有在 crates.io 發佈；把它的元件包起來的 `fanta-gpui-*` 系列也是 GPL-3.0-or-later（crates.io metadata）。本專案 v1 的依賴授權政策只接受 MIT／Apache／BSD／CC0／OFL（spec §4.6），所以這條路要排除。官方 **gpui** repo 的 crates 則是 Apache-2.0，兩者不要混為一談。

---

## 2. 生態盤點

### 2.1 候選套件對照

GPUI Kit 的 repo 現在叫 [`longbridge/gpui-kit`](https://github.com/longbridge/gpui-kit)；`longbridge/gpui-component` 會轉址過來，舊 crate 名 `gpui-component` 仍以同名發佈 1.0.0。以下日期與版本都是 2026-12-15 的 crates.io／GitHub 查詢結果。

| 來源（版本） | 引擎 pin | 授權 | 維護／採用訊號 | 覆蓋與限制 | 對本專案的判定 |
| --- | --- | --- | --- | --- | --- |
| 官方 `gpui 0.3.0`／main | 官方 | Apache-2.0 | release 稀疏；main 活躍 | 有 AccessKit、focus、輸入與列表 primitive，有 examples；沒有 widget，沒有 focus trap | 基礎；widget 要自建或找套件 |
| GPUI Kit 1.0.0（`gpui-kit`／`gpui-component`／`gpui-base`） | `gpui =0.3.0` 精確 pin；可選 `gpui-fast 0.1.23`；derive 用 `gpui-pre-macros =0.3.16` | Apache-2.0；文件 CC BY 4.0；icons Lucide ISC | 2026-09-03 的 0.6.0 起每週 release 到 1.0.0；22,776 stars；2026-12-15 仍有 push；自稱 Longbridge Pro 在用；有大量 gpui test | 75+ documented components；涵蓋本專案大部分控制項；**沒有拖曳式數值欄位**；`gpui-component` 是完整 styled 系統，`gpui-base` 無樣式 | 唯一廣泛且目前相容官方 0.3.0 的候選；建議只用 base 層 |
| `gpui-cupertino 0.0.1` | `gpui ^0.3.0` | Apache-2.0 | 2026-12-12 首版；README 自己說 API 不穩、建議 pin revision；打包原始碼內找不到 test | Apple HIG 風格 toolbar／menu／popup／list／checkbox／progress／sheet 等；風格固定 | 引擎相容但風格與成熟度不符；不用 |
| `gpui-form 0.13.0` | 核心無 gpui pin；component/collection 搭配 `gpui-kit =1.0.0` | MIT OR Apache-2.0 | 2026-12-14 更新；26 stars | 表單 schema／derive／驗證層，不是 widget 套件 | 設定頁只有幾個選項欄位，不需引入 schema 框架 |
| `bezel 0.3.0`／`bezel-ui 0.3.0` | 自家 fork `bezel-gpui 0.4.0+gpui.cb5490` | MIT | 2026-08 建立；226 stars；正在快速變動，README 明說 API 會變 | SwiftUI-lean 的 token／motion／元件；組合框、選單、popover、modal、input/IME、list／table／scroll 都有；用 AccessKit 做 automation | **引擎不是官方 gpui**；採用即換引擎，超出本 map 已定範圍 |
| Ely GPUI Components／`ely-core 0.2.0` | `gpui-pre =0.3.10` | MIT | 2026-10-26 的版本；298 stars；README 自述 early、由 AI agents 寫、沒有任何 crate 被簽為 stable | 宣稱 1,272 components；實際打包原始碼約 238 檔；有 role／aria | **引擎是 snapshot**，成熟度低；不建議 |
| Arc-rs／`arc-ui 0.4.0`／`arc-gpui 0.4.0` | 經 `arc-gpui-kit 0.4.0` 與 `arc-gpui-runtime`，落到 `gpui-pre =0.3.14` | crates.io 標 MIT（repo metadata 是不同的 Other） | 2026-12-06；4 stars；自稱 93+ 元件、329 tests | 移植自 Arc UI 的完整設計系統，含 scrub input；建在 gpui-kit 的 fork 上 | 引擎與套件都偏 fork；低採用；不用 |
| `gpui-deck 0.0.4` | `gpui-pre =0.3.12` | Apache-2.0 | 2026-11-28；0 stars；早期 | headless 行為、app 擁有呈現；42 families／23 recipes，CLI 複製 source 進專案 | 方向值得觀察，但引擎是 snapshot、版本極早 |
| `gpui-ce 0.3.0` 生態／`gpui-glint 0.1.3` | `gpui-ce` fork；glint 仍 pin `gpui-ce =0.2.2` | Apache-2.0／MIT | gpui-ce 0.3.0 是 2026-10-20；glint 0.1.3 是 2026-10-12 | 社群 fork 有自己的 API 差異；glint 綁舊版 gpui-ce | 不是官方引擎，也不在當前版本；不用 |
| `gpui-pre 0.3.16`／`gpui-fast 0.1.23` | 引擎本身（不是 widget kit） | Apache-2.0 | gpui-pre 最後 0.3.16（2026-12-07），owner 是 huacnlee，非 Zed；gpui-fast 是 Longbridge 的 fork（2026-12-14），GPUI Kit 可選用 | 沒有 widget | 不走；只有 map 改 engine 決策時才需重新評估 |

附帶說明：GPUI Kit 的 `gpui-pre` **feature 名稱**與 crates.io 的 `gpui-pre` 套件不是同一條線。GPUI Kit 1.0.0 的 workspace manifest 寫的是 `gpui = { version = "=0.3.0" }`，所以 `features = ["gpui-pre"]` 實際解析到官方 `gpui 0.3.0`；但它把 `gpui_macros` 換成 `gpui-pre-macros =0.3.16`。這點在讀 README 的「gpui-pre backend」時很容易誤會。另外，GPUI Kit 1.0.0 會用 `gpui-fast` 作為可選 backend。以上兩個事實都來自 [tag v1.0.0 的 workspace manifest](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/Cargo.toml#L62-L84) 與 [README](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/README.md)。

### 2.2 GPUI Kit 1.0.0：三層結構

- `gpui-kit` 是 facade，`gpui-base` 是「unstyled behavior, state, and infrastructure」，`gpui-component` 是「complete styled UI system」（[README](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/README.md#L11-L30)）。`gpui-kit` 的 `open_window` 會自動掛上 Base `Root`（[`crates/kit/src/lib.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/kit/src/lib.rs#L195-L215)），所以用 facade 時不需要自己包 Root。
- 維護／節奏：0.6.0（2026-09-03）之後每週一版，0.13.0 到 1.0.0 只隔一週；repo 的 star 數 22,776，最近 push 2026-12-15。這是活躍專案，但同時也是高變動的 1.0.0：從 0.6 到 1.0 不到四個月。升級時要預期 API 變動。
- 授權：程式碼 Apache-2.0，符合 §4.6。文件另以 CC BY 4.0 提供（不是產品依賴）；預設 icons 來自 Lucide，ISC——嚴格說不在 §4.6 列出的 MIT／Apache／BSD／CC0／OFL 清單裡，但只要不啟用 `assets` 就不會帶入。
- 覆蓋：`crates/component/src/lib.rs` 列出的模組包含 toolbar、button（含 dropdown_button）、alert、checkbox、combobox、select、dialog、form、input（含 number_input、textarea、search）、list、menu、notification、popover、progress、status_bar、table、tab、tooltip、tree、virtual_list、theme、dock、chart 等，對照本專案的需求幾乎是超集（[`lib.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/lib.rs#L27-L106)）。
- 設計系統／主題：`Theme` 有可調的 `colors`、`font_family`、`font_size`、`mono_font_family`、`mono_font_size`、`radius`、`radius_lg`、`focus_ring` 等（[`theme/mod.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/theme/mod.rs#L162-L220)），`Root` 以 `Theme.font_size` 設 `window.rem_size`（[`root.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/root.rs#L978-L984)）。所以專案的深色 palette、12／14／16 字級、零圓角在 token 層面可以表達；但元件自己的大小（`Size`）、padding、動畫與 layout 仍是套件決定。`gpui-base` 的 README 明說「Button::new 預設沒有 padding、背景、radius、size；unstyled 是明確的 API 契約」（[`crates/base/README.md`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/README.md#L38-L45)）。
- 無障礙與焦點：`gpui-base` 有 [`FocusTrapElement`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/src/focus_trap.rs#L14-L60)，Dialog 的關閉路徑用 `close_on_escape`、`close_on_backdrop_press`、`.occlude()`，而 `crates/component/src/dialog/dialog.rs` 內有 focus trap、聚焦還原與「焦點不跑到背景」的測試；Alert 使用 `Role::Alert`（[`alert.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/alert.rs#L186-L200)），Checkbox 有 `tab_stop`（[`checkbox.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/checkbox.rs#L137-L143)）。GPUI Kit README 也把 AccessKit 與 UI integration testing 列為賣點。
- headless：`gpui-kit` 有 `test-support` feature 與 [`TESTING.md`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/kit/TESTING.md)，可以做 headless window 的點擊、鍵盤、focus、AccessKit 樹與渲染測試；實際渲染的 target 在 Linux 用 WGPU、macOS 用 Metal，Windows 的 interaction/layout suite 可跑但 rendering target 會被跳過（原因是 0.3.0 的 Windows 沒有 headless renderer，與 §1.4 一致；文件裡寫的是 pinned GPUI 0.3.8，與 1.0.0 實際 pin 的 0.3.0 不一致；本票未能確認原因，但不影響上面關於 headless 限制的結論）。這套測試輔助是 GPUI Kit 相對本專案自建層的實質優點，但仍只測它的元件，不等於本專案的行為。
- 已知空缺：`NumberInput` 只有 stepper 按鈕與 Up／Down 鍵（[`number_input.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/input/number_input.rs#L11-L22)），在打包的原始碼裡找不到拖曳改值的 handler。`DropdownButton` 與 menu 有，但本專案只有 compact toolbar 的一個「更多 ▾」，用不用整套 menu 見 §3。
- 內建字串與 locale：`rust-i18n` 的 `locales/ui.yml` 有 `zh-TW` 字串，`gpui-component` 有 `set_locale()`（[`component/src/lib.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/lib.rs#L128-L163)）。本專案的 UI 字串仍應留在 `ui/strings.rs`；這只減少套件內建提示需要自己翻譯的成本，不保證所有 accessible label 都繁中。
- 預設 features：`gpui-kit` 預設開 `gpui-pre`、`component`、`assets`、`x11`、`web-threads`。若不要 7.3 MB／1,831 個檔案的 Lucide 資源，可關 `assets`；本專案工具列用 ASCII 短標籤，不使用圖示字型，不需要預設 assets。若只要 base，官方 README 建議 `gpui-kit = { version = "1", default-features = false, features = ["gpui-pre"] }`，Linux 再加 `x11`（[`crates/base/README.md`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/README.md#L52-L59)）。

### 2.3 gpui-base 1.0.0：無樣式的行為層

- `gpui-base` 自述是給「想擁有自己 design system 的應用」用的，提供 interaction、focus、accessibility 語意、animation、virtual lists、theme tokens 等，不施加視覺風格（[`README`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/README.md#L7-L24)）。
- 直接可用的元件（[`lib.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/src/lib.rs#L100-L260)）：`Button`、`Checkbox`、`Input`／`Textarea`／`NumberInput`、`Select`、`Combobox`、`Dialog`、`AlertDialog`、`Sheet`、`Popover`、`Tooltip`、`Progress`、`Toolbar`、`Scrollbar`、`VirtualList`（含水平 `h_virtual_list`）、`Tree`、`Table` 等。`FocusTrapElement` 也在這層。
- **沒有**：現成的 Menu／Dropdown、StatusBar、banner／Alert。這些對本專案都不難用 base 的 Button／Popup／Positioner 與普通 `div` 組合，但表示「mix」方案仍要寫一些元件。
- 行為測試：有 `test_support` 模組（`test_support` feature），可從 AccessKit 樹讀 role、label、state、focus，加上 `TestAppContext` 的輸入模擬；`Button` 自己處理 pointer、Enter、Space 與 disabled／selected／tab_stop（[`test_support.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/src/test_support.rs)、[`README`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/README.md#L115-L130)）。
- 成本：基於同一條版本線，仍精確 pin `gpui =0.3.0`；它把 markdown／html5ever／ropey／text editor／lsp-types 等一大包放進同一個 crate，即使本專案只用它的輸入與 dialog，也無法只編譯一小部分。相對 bare 依賴圖只多 30 個套件（見 §4），但編譯時間上是否划算未量。

### 2.4 其他套件為什麼不列入推薦

- **引擎不是官方 gpui**：bezel 用自己的 `bezel-gpui` fork；Ely／gpui-deck／arc-gpui 綁 `gpui-pre` snapshot；gpui-ce／gpui-glint 綁社群 fork 且版本落後。它們的元件往往比 GPUI Kit 更花俏（Arc 有 scrub input、bezel 的 input 有 IME 模組），但採用其中任何一個，就等於把票 #29／#31 的平台、依賴與 Windows 結論重新做一次，也讓後續升級綁到另一個維護者。以本 map 已定的「以 gpui 取代 egui、平台承諾不變」而言，這不是同一個決策，不能當 widget 套件來選。
- **snapshot 不是官方 release**：`gpui-pre 0.3.16` 的 owner 是 huacnlee（GPUI Kit 作者），不是 Zed；其 crate metadata 記的是 `zed@344bcda`。票 #31 已經把 gpui-pre 列為不建議產品候選，並指出 Zed 在 2026-12-09 移出 monorepo 後這條 snapshot 管線已停止。依賴它的套件也會繼承這個風險。
- **風格與成熟度**：gpui-cupertino 是 Apple HIG 風格，0.0.1 且沒有測試；gpui-form 是表單層，不是 UI 套件。
- **測試支援**：GPUI Kit 的 `test-support` 與 headless 測試能力見 §2.2。bezel 有以 AccessKit 樹為基礎的 `automation` 模組；Ely 打包原始碼內有約 340 個 `#[gpui::test]` 標註（grep 計數，不是執行結果）；Arc 的 README 宣稱 329 tests；gpui-cupertino 打包原始碼內沒有 test。這些都不能當成它們在官方 gpui 0.3.0 上跑過 headless 的證據，本票也沒有重跑。
- **GPL**：Zed 的 `crates/ui` 與 `fanta-gpui-*` 系列是 GPL-3.0-or-later，依 §4.6 排除。

**與前四張票的關係**：app-model 票 #32 已指出 gpui core 沒有 modal／focus trap／文字輸入；deps 票 #31 已指出 gpui 0.3.0 的 C 連結、Windows GNU 建置與 `unicode-properties` 並存問題；platform 票 #29 已確認 WSLg 的 Wayland/X11 可開窗與 Noto TC 字型；rendering 票 #30 已確認 Linux lavapipe 可作 headless image render。本票不重做這些，只把它們當成 widget 選擇的邊界條件。

---

## 3. 對照本專案的控制項需求

### 3.1 目前真正用到的 UI 面積

`src/app/viewer.rs` 內的 egui 用法很集中：`egui::Window`（設定、說明、未存變更、覆蓋確認、抽屜等 modal/overlay）、`ComboBox`（工具列、清單位置、按鈕呈現、裁切比例）、`DragValue`（裁切 X／Y／W／H）、`ui.checkbox`（顯示清單、顯示隱藏檔）、`menu_button`（compact 工具列的「更多 ▾」）、`ScrollArea`；`ScrollArea` 用於設定、說明與清單。沒有 Slider、TextEdit、右鍵選單或選單列；進度條、banner、狀態列、工具列與縮圖清單目前都是自繪或自組（[`viewer.rs`](../../src/app/viewer.rs)）。v1.1／v1.2 的 UI delta 沒有新增控制項類型。spec §5.9 明說 v1 沒有右鍵選單、沒有選單列、沒有語言切換；§5.1 的「三種密度」是縮圖 S／M／L（56／80／112 px，膠卷高度為密度＋40 px），不是元件密度；字級 12／14／16 才是全域文字設定。這會影響下面套件取捨。

### 3.2 需求對照表

| 本專案需求 | 官方 gpui 0.3.0 | `gpui-base 1.0.0` | `gpui-component 1.0.0` | 對本專案的備註 |
| --- | --- | --- | --- | --- |
| 工具列／按鈕（17 個 Command、短標籤、可換行） | 有 div／key／focus primitive 與 example；按鈕要自建 | 有 `Button`、`Toolbar`、`ToolbarGroup`，無樣式 | 有 `Toolbar`、`Button`、`IconButton` 等 | 本專案的內距、高度、換行與短標籤是自有版型；三種按鈕呈現（short／short_full／full）也要自己的呈現層 |
| 選單按鈕（「更多 ▾」） | 有 `anchored`／`deferred`，沒有 menu widget | 沒有現成 Menu；可用 `Popup`／`Positioner`＋`Button` 組合 | 有 `DropdownButton`、`menu` | 只有一個選單；自建或 base 組合即可，不需要整套 menu 系統 |
| 設定／說明／確認 modal（sheet、遮罩、Esc、背景不可互動） | 只有 `deferred`／`.occlude()`；**沒有 focus trap** | 有 `Dialog`／`AlertDialog`／`Sheet` 與 `FocusTrapElement`，已處理 focus 與 Esc | 有 `Dialog`（含 focus trap、backdrop、關閉後還原焦點；原始碼與測試可證） | 若用 base，modal 行為可直接沿用，但外觀與寬度由自己定；若只用 core，要自己寫 trap |
| Checkbox | 只有 role／事件 primitive | 有 controlled `Checkbox`（含 `tab_stop`、角色與語意） | 有 controlled `Checkbox` | 兩者都夠；本專案只有兩個 |
| Combo box（設定頁四個選項類欄位、裁切比例） | 只有輸入與 overlay primitive | 有 `Select`／`Combobox`；Escape 與點擊外部關閉 | 有 `Combobox`／`Select`，有鍵盤與關閉路徑 | 需要自訂選項顯示（短標籤）；base 的行為可省不少 |
| 數值欄位（X／Y／W／H，文字輸入＋拖曳） | 要自己寫 `EntityInputHandler` 與拖曳 | `NumberInput` 有 stepper／Up／Down；**沒有拖曳改值** | `NumberInput` 有 stepper／Up／Down；**沒有拖曳改值** | 這一項不管選哪條路都要自建拖曳層；若用 base，可用它的 `NumberInput`／輸入狀態作為文字編輯底層 |
| 滾動清單／縮圖列（rail 垂直、filmstrip 水平、10k 檔） | 有 `uniform_list`／`list` 與 scroll；水平要自建 | 有 `VirtualList`、`h_virtual_list`、`Scrollbar`、`ListSettings` | 有 `list`／`table`／`virtual_list` | 縮圖的密度、快取、失敗 ⚠、hover 原因是本專案狀態；清單 layer 要自己接資料。base 的水平虛擬清單是實質便利 |
| 狀態列（26 px、左索引／檔名、右尺寸／縮放／格式） | 自建 | 沒有專門元件；用 `h_flex`／文字照 §5.7 自組 | 有 `StatusBar`（left／center／right） | 本專案是自己版面；套件 StatusBar 的 py／px 也要蓋掉 |
| 錯誤 banner（兩行、錯誤底色、× 可關、畫布頂端） | 自建 | 沒有 banner／Alert；可用普通 div＋Button 自組 | 有 `Alert`：`Role::Alert`、variant、title、on_close | 功能對得上；外觀仍需對 spec §5.8；若用 base 就要自己畫，但很薄 |
| 進度條（畫布頂端 2 px，>200 ms） | 自建 | 有 `Progress`／Track／Indicator，可自己定高度 | 有 `Progress`，可用 `Size::Size` 自定高度，必要時 `radius` 0 | 2 px 的細條用 base 或自建更順；component 也能組成 |
| Overlay／tooltip／popover | 有 `deferred`／`anchored`／`.occlude()` | 有 `Popover`、`Tooltip`、`Sheet` 與 focus trap | 有另外一組 overlay、hover card、notification 等 | 本專案只有 banner、modal、tooltip 與「更多」選單；不需要 notification／dock／chart |
| Focus trap／鍵盤語意 | 有 `FocusHandle`、`tab_stop`、key context 與 AccessKit API；沒有 trap 實作 | `FocusTrapElement`、Dialog 的 focus 管理、控制項鍵盤語意 | component 建立於 base 上，Dialog 有 focus trap；多數元件有 role | 這是 base 最明確的加分項；core-only 要自建。v1 不把螢幕閱讀器當 gate（§1.3），但鍵盤 focus 是功能需求（§5.6） |
| Headless 測試（點擊、鍵盤、focus、a11y 斷言） | `TestAppContext`／`VisualTestContext`／`HeadlessAppContext`；0.3.0 Windows 無 renderer | base 提供 `test_support` 的 element snapshot；仍受 gpui 限制 | 有完整的 `gpui-kit::test` helper 與大量測試 | 不選 kit 也能用 core 測試；但 UI 斷言 helper 要自己長出來。kit 的 headless 測試經驗值得抄，不一定需要依賴 |

### 3.3 樣式、字級與「不強迫 design system」

- 本專案的色彩、字級、短標籤與 26 px 狀態列等，是 spec §5.1 的硬規格；套件的預設 palette 不能直接用。`gpui-component` 的 `Theme` 可以在 token 層改色、字型、字級、圓角與 focus ring，且 `Root` 會把 `Theme.font_size` 設成 rem 基準；所以**深色、三種字級**是可表達的。`ui.density` 是縮圖尺寸，不需套件提供 density。
- 但 `gpui-component` 是「complete styled UI system」：按鈕 padding、控制項高度、menu／dialog 動畫、部分間距由元件與 `Size` 決定，沒有全面「用本專案 token 重算」的介面。spec §5.1 允許「原生 widget 外觀不同」，所以這未必是阻擋，但如果目標是盡量沿用本專案的每個尺寸與簡潔風格，styled 層會增加改主題與覆寫的工作。`gpui-base` 的 README 明確把這條路定位成「application-owned design system」，這是它存在的理由。
- 預設 assets（Lucide）對本專案的短標籤不是必要；`gpui-kit` 可關 `assets` 以避免 7.3 MB 圖示資源進入 binary。字型方面，本專案的 Noto TC 子集可用 gpui 的 font 載入；平台的票 #29 已驗證可顯示，但 component 的 `font_family` 要設對，否則會落到系統字型或 tofu。
- i18n：GPUI Kit 的內建字串有 `zh-TW`，但本專案的 UI 字串集中在 `src/ui/strings.rs`；套件只能降低少數內建 label 的翻譯成本，不能取代自己的字串表。

### 3.4 可及性與鍵盤

本專案的 v1 §1.3 不承諾螢幕閱讀器，§5.10 也列為已知限制；map #28 說這些 egui 限制不是 gate，gpui 若有改善就採用。gpui 0.3.0 的 AccessKit 已經讓每個控制項有機會被螢幕閱讀器讀到，但文件自己說 role **不會** 自動給鍵盤操作或焦點管理；因此「用 kit」並不等於自動有無障礙，還是要給 key context、tab order、aria label 與按鈕的 Enter／Space 行為。`gpui-base` 的元件把這些行為做了一部分（Button、Checkbox、Dialog、Select 等），`gpui-kit` 的 element snapshot 測試可以驗證。若選 in-house，a11y 是額外成本；若不列入 v1，則可以低優先處理，但不應阻擋鍵盤操作。

### 3.5 Headless 測試可行性

app-model 票 #32 已確認 gpui 0.3.0 的 `TestAppContext` 能模擬輸入與時間；rendering 票 #30 已用 lavapipe 驗證 Linux headless image render。對 widget 決策的影響：

- **只用 gpui core**：測按鈕點擊、焦點循環、modal Esc、設定 combo、數值欄位改值，需要自己用 `TestAppContext` 或 `VisualTestContext` 拉出 view；沒有現成的 element finder／a11y assertion，但自己寫並不難。真正的視覺截圖測試在 Linux 可用 `HeadlessAppContext`＋WgpuHeadlessRenderer，前提是 lavapipe 正常；0.3.0 的 Windows 只能做互動測試。
- **用 GPUI Kit**：`test-support` 提供 `window.find()`、role／label／focus 查詢、`pointer_move` 等；能對「本專案的 widget」直接 assert；GPUI Kit 自己也用這套測試 Dialog 的 focus 與 virtual list。這是它最有價值的部分之一。若最後選 base 層，`gpui-base` 的 `test_support` 仍可用，只是少了 styled component 的 helper。
- **官方 main**：有 Windows D3D11 headless 與 gpui_visual_tests；若 map 選 main，視覺回歸在 Windows 也能做，但 gpui_visual_tests 不是公開套件、也沒有 golden baseline 管理，只是一個可參考的 catalog／比較工具。它仍不能取代 WSLg 的真人操作與 Windows 實機 CPU／RSS gate。

### 3.6 一個必須明確承認的空缺：拖曳數值欄位

`egui::DragValue` 是本專案 crop 欄位的互動核心（滑鼠垂直拖曳改數值、可打字、範圍限制）。GPUI Kit 1.0.0 的 `NumberInput`（component 與 base 兩層）**沒有** 等價的拖曳手勢；只有 stepper 與 Up／Down 步進。這意味著：

- 選 GPUI Kit 也要自己寫一層 pointer press／move／release → 改值的 wrapper，或修改／fork `NumberInput`（後者要維護 diff）。
- 選 in-house 則本來就要寫這個欄位；文字輸入部分（按鍵、selection、IME、commit）可參考官方的 918 行 input example，或借用 `gpui-base` 的 InputState（若採用 base）。
- 沒有 controller／FocusTrap 套件會自動解決這個問題。任何「選一個 kit 就全部有」的預期都應修正。

---

## 4. 成本

### 4.1 依賴圖

以下是在 scratch（`x86_64-unknown-linux-gnu` target）用相同命令量到的去重 `name version` 數；命令：

```sh
cargo tree --target x86_64-unknown-linux-gnu -e normal,build --prefix none
```

| 依賴集合 | 啟用的 feature／版本 | 去重後 name+version |
| --- | --- | --- |
| 官方 gpui + gpui_platform | `gpui =0.3.0`；`gpui_platform =0.3.0` features `font-kit,wayland,x11` | 443 |
| 官方 gpui + gpui-base 層 | `gpui-kit =1.0.0`，`default-features=false`，features `gpui-pre,x11` | 473（+30） |
| 官方 gpui + gpui-component | `gpui-component =1.0.0`；`gpui_platform` 同上 | 511（+68） |
| gpui-kit 1.0.0 預設 | `gpui-kit =1.0.0` 預設 features（gpui-pre、component、assets、x11、web-threads） | 519（+76） |

- 這些數字包含 root、build-dependencies 與 proc-macro crate；它是依賴解析結果，不是編譯時間，也不代表 binary 大小。現行 `Cargo.lock` 是 470 個套件，只可當量級參考；兩者的 graph 內容完全不同。
- base 層多出的 30 個 name+version 包含 markdown、html5ever、ropey、lsp-types 等 text/editor 基礎設施；component 再多出 rust-i18n、toml、notify、ignore、x11 相關等。即使本專案不用 markdown／editor，這些也會被編譯，因為它們是單一 crate 的相依。
- 版本重複：bare gpui graph 本身已經有 ashpd、fontdb、zbus 等重複版本（例如 ashpd 0.13.13＋0.14.3）；gpui-base 再加入 bitflags、jiff、phf、rand 的重複版本，component 再加入 itertools、toml stack 的重複版本。這會增加編譯與可能增加 binary，未量化。
- `*-sys` 比較：kit 預設相對 bare 只多 `inotify-sys`（`notify` 的 Linux 部分）；**沒有發現新的外部 C 函式庫**。gpui 本身必帶的 libxkbcommon、libxcb、fontconfig、freetype 與 Vulkan 需求（票 #31）不會因選 kit 而消失，且 README 與 spec §2.3、§3.8 的「純 Rust build」承諾已經被 gpui 破壞，這是 map 要另外處理的契約變更。
- 資源：`gpui-kit` 預設 assets 的 unpacked 目錄是 7.3 MB、1,831 個檔案（Lucide 圖示等）；不開 `assets` 就不會進 binary。實際 release binary 大小未量。
- 我沒有編譯任何一種組合。票 #31 曾在本機以 7.6 GiB 記憶體建 gpui-only graph，在第 269 個 crate 被 OOM；因此「compile time 與記憶體」必須在 prototype 票實測，不能從 package count 推論。

### 4.2 版本耦合

- GPUI Kit 1.0.0 的 workspace 精確 pin `gpui =0.3.0` 與 `gpui-pre-macros =0.3.16`。這對本專案的好處是：只要 pin 官方 0.3.0，就有一致的組合；壞處是：不能直接與官方 main 的 git pin 共存，除非 patch／fork，而且官方 0.3.0 之後若出 0.3.1 或 breaking API，要等 kit 發版並處理可能的新 API。
- GPUI Kit 的釋出節奏（每週）比 official gpui 快很多；它的 `gpui-pre` feature 名稱與 snapshot 套件同名，但實際用官方 0.3.0，這是閱讀 manifest 才能確定的細節。維護者必須持續追 gpui release；如果本專案需要長時間停在 0.3.0，GPUI Kit 目前精確 pin 這個版本，組合相對可重現；但升級路徑仍要由本專案測試。
- 與 egui 0.38 並存：票 #31 已確認 released 0.3.0 在 wasm target-specific dependency 上與 `unicode-properties` 有版本衝突；GPUI Kit 走 0.3.0，所以不會解決這個問題。若遷移要讓 eframe 與 gpui 並存，必須採用票 #31 列的官方 main 路徑或直接依賴平台 crate；那時 GPUI Kit 1.0.0 也不是直接可用。
- Windows 建置：票 #31 的 0.3.0 GNU cross-build shader 問題，GPUI Kit 沒有改變；它提供 `gpui-fast` backend 與 Windows manifest 相關 feature，但本票沒有驗證那條路能不能解決 shader／GNU build，應視為未知。

### 4.3 授權與維護

- 候選中 GPUI Kit 的程式碼（Apache-2.0）、gpui-cupertino（Apache-2.0）、gpui-form（MIT/Apache-2.0）、bezel（MIT）、Ely（MIT）等以寬鬆授權為主，符合 §4.6；GPUI Kit 的文件（CC BY 4.0）與預設 icon assets（Lucide ISC）是另外的授權，不用就不引入。Zed 的 UI 與 fanta 是 GPL，排除。
- GPUI Kit 的 repo 活躍度與產量都很高（22,776 stars、每週 release、2026-12-15 push、自稱已用於 Longbridge Pro）；但 1.0.0 是新里程碑，從 0.6 到 1.0 只花了約四個月，0.5→0.6 之前還有一段較長的低潮。這種「高速大重構」對追蹤是成本，不能只因 22k stars 就當作長期穩定保證。
- 引擎層面的維護（gpui 本身）仍是 pre-1.0、無 MSRV、稀疏 release、無 LTS；這與 widget 套件無關，但本專案必須把它當成整體風險。若用 kit，等於同時接受兩層（gpui 與 kit）的 breaking 風險。

---

## 5. 建議

### 5.1 方向：mix，偏好 unstyled 行為層而非完整設計系統

**以官方 gpui 引擎為前提，採用 `gpui-base` 作為互動行為層，自己擁有呈現與本專案的 chrome；不採用 `gpui-component` 的 styled 元件，也不改用 engine fork／snapshot。**

具體切法：

- 用 `gpui-kit` facade 的 base-only 組合（`default-features = false`，`gpui-pre` 與 Linux 所需的 `x11`），讓它 pin 對的 gpui、掛好 Root，並提供 focus trap、dialog、checkbox、select／combobox、輸入狀態、virtual list、scrollbar、progress 與 a11y 語意；不要啟用 `component` 與 `assets`。
- 呈現與本專案專屬 UI 自建：工具列按鈕（含三種短／完整呈現與換行）、compact「更多 ▾」選單（用 base 的 Popup／Positioner／Button 組合）、狀態列、兩行錯誤 banner（Role::Alert 可由自家 div 提供）、2 px 進度條（用 base 的 Progress parts 或自己畫）、縮圖 rail／filmstrip／drawer（密度、快取、⚠、hover 原因全是本專案狀態）。
- 拖曳數值欄位自建（可包在 `gpui-base` 的 `NumberInput` 外，用 pointer press／move／release 改值；倘若不想外掛，base 的 InputState 仍可提供文字編輯與 IME）。這是必須排進實作票的工作，無論最後選擇哪條路。
- 設定頁的 modal 用 base 的 `Dialog`／`Sheet`，套用本專案寬度（560／620 px）、背景遮罩、Esc 優先序與焦點還原；這比自寫 focus trap 風險低。v1 的 `ConfirmUnsaved`／`ConfirmOverwrite` 也維持 in-window modal，不用平台 prompt。
- 把主題色、字型（Noto TC 子集）與 12／14／16 字級接到 base 的 theme／rem；字串仍在 `ui/strings.rs`。

### 5.2 為什麼不是 `gpui-component` 全套

- 它確實是最成熟、最廣泛、目前唯一相容官方 0.3.0 的現成 kit；若這個專案的目標是「最快有 75+ 元件、可接受它的視覺語言」，它會是合理選擇（但仍要自己補拖曳數值欄、處理 theme 與升級）。
- 但本專案只有約 10 種控制項，且 toolbar、banner、status bar、progress、縮圖 list 本來就要依 spec 自組；styled 層的按鈕、dialog 動畫、menu、status bar 等都還要再調校外觀，省下的不一定比自己用 base 多。它額外帶來 +39 個依賴（相對 base）、預設 7.3 MB assets（可關）與一套會演變的設計系統。
- 更重要的是，本專案目前沒有理由同時吃兩套設計系統：spec 的深色與尺寸是唯一視覺契約。base 層已提供最難的 focus／modal／input／select／virtual list 行為；把呈現留給自己，才不會在升級時被「kit 加了一個新的 menu 動畫／notification」牽動。

### 5.3 為什麼不直接從 gpui core 自建全部

- 若只依賴官方 `gpui 0.3.0`，所有 primitive 都在，但 focus trap、modal 的 focus 還原、checkbox／select／combobox 的鍵盤與成立狀態、文字輸入與 IME、virtual list／scrollbar、a11y role 都要自己重做。這些正是 app-model 票 #32 列為「widget 層重寫」的主要成本，也是 base 只多 30 個套件便能拿到的部分。
- 本專案幾乎沒有一般文字輸入，確實讓 core-only 比一個大型 app 可行；所以 core-only 是一個可接受的 fallback（尤其在 map 選 main 的時候）。但若 map 選 0.3.0，使用 base 的風險／成本比（少寫 focus trap 與輸入狀態，換來一個 maintained dependency）比較划算。建議用一個小 prototype 驗證這個判斷，而不是直接全自建。

### 5.4 為什麼不選 engine fork／snapshot 的 kit

- bezel、Ely、Arc、gpui-deck、gpui-glint 全都要求換掉官方 gpui（bezel-gpui、gpui-pre、gpui-ce），而 gpui-pre 是非官方 snapshot、gpui-ce 是 API 已分岔的社群 fork。選這些等於把 UI 平台決策再打開一次，並可能讓 WSLg、Windows 測試建置、C 依賴與 app-model 的結論全部重驗。
- 如果只是喜歡其中某個控制項（例如 Arc 的 scrub input），應該把那個控制項的**行為**當成參考，必要時自行實作，而不是引入整個 engine + design system。`gpui-deck` 的 source-owned 模式值得日後觀察，但 0.0.4、0 stars、gpui-pre 的現狀不足以承擔本專案。
- `gpui-cupertino` 雖相容官方 `^0.3.0`，但 0.0.1、Apple HIG 風格、無測試，且不是為本專案這個深色短片語境設計；不列為現在的方向。

### 5.5 前提與版本條件

- 上面的建議預設 map 接受票 #32／#31 的「官方 gpui 0.3.0 精確 pin」路線（可另外處理 Windows shader 與 C 連結契約）。
- 若 map 最後選 official main 的 git pin（例如為了 egui 並存或 Windows GNU build），GPUI Kit 1.0.0／base 的 `=0.3.0` 需求現在無法滿足；此時要嘛等 GPUI Kit 發對應版本，要嘛以 gpui core 自建最小 widget 層（focus trap、input、popup 自己寫）。不要把「base 可用」當成不依賴版本決策的事實。
- 不建議先因為 widget 而選 engine；widget 層的可用性應該在 engine 決策之後再定案。

### 5.6 建議的驗證 prototype（尚未做）

在實作票前用小 prototype 確認：

1. `gpui-kit` base-only（或直接 base）在 WSLg 開窗、載入 Noto TC、設定 theme 顏色與 12／14／16 字級，已能顯示中文、focus ring 與 AccessKit label；在 llvmpipe 下可跑 interaction 測試與一次 headless 截圖。
2. 一個含兩個 select、一個 checkbox、一個 numeric input 與一個 Dialog 的小畫面，用 `TestAppContext` 測試 Tab／Shift-Tab 的 trap、Esc 優先序、backdrop 點擊、關閉後焦點還原；確認 base 的行為能滿足本專案的 modal gate。
3. 拖曳數值欄位的 pointer capture／cursor／step 行為能接上 base 的 InputState，且輸入時全域快捷鍵停用。
4. 用 10k 檔的資料模擬 rail 與 filmstrip，量測虛擬化的捲動與記憶體。
5. 量 compile time、release binary 大小與 idle CPU（尤其確認沒有套件動畫在靜止時造成重繪）。
6. 驗證 Windows GNU cross-build 是否仍需要票 #31 的 shader／main 路線；這個結果會反過來決定 base 能不能用。

這些都未在本票執行；沒有它們，就不能把「mix」寫成已驗證的實作方案。

---

## 6. 明確未知

- GPUI Kit 與 gpui-base 在本機能否成功編譯、在 WSLg（llvmpipe／Wayland／X11）上的行為如何，未測。compile time、binary 大小、idle CPU 未量。GPUI Kit 的 workspace 沒有宣告 `rust-version`（只有 edition 2024）；本機 Rust 1.100.1 是否可建未驗證。
- GPUI Kit 的元件在 Noto TC、12／14／16 字級與本專案精確深色 palette 下實際外觀如何，未看過；主題能覆寫不代表所有細節都可對齊。
- `gpui-base` 的 Dialog focus trap、Select／Combobox 的鍵盤與 Click-outside、InputState 的 IME／selection 在 Wayland、X11、Windows 各自的表現，未在本機驗證；套件的測試是它的環境。
- 拖曳數值欄位要包在 base 的 NumberInput 上，或自己寫一個 element，尚未設計；工作量未知。
- GPUI Kit 的測試輔助是否真的能在本專案的 headless 環境（Linux、lavapipe）跑完整 rendering target，未測；套件文件只提到它自己的 CI。
- 若 map 選官方 main：GPUI Kit／base 1.0.0 的相容性、何時會有對應版本，未知；`gpui-pre-macros` 與 main 的搭配也未驗證。
- 官方 0.3.0 的 AccessKit 在 Linux AT-SPI（WSLg 可能沒有完整 session bus／reader）的可用性，未測；v1 也不把螢幕閱讀器當 gate。
- 授權：GPUI Kit 程式碼 Apache-2.0 符合 §4.6；文件 CC BY 4.0 與預設 Lucide icons 的 ISC 不在 §4.6 的清單裡，若照建議不啟用 `assets`／不抄文件，就不會引入；實際使用範圍未逐項審。Zed UI／fanta 的 GPL 已排除。
- 本票沒有評估 GPU／記憶體需求；`gpui-base` 的 text／editor／markdown 依賴是無條件帶入的（見 §4.1），即使本專案不用 editor。
- gpui 0.3.0 與 egui 0.38 的並存問題（票 #31）會直接限制「先加套件、後移除 egui」的漸進路線；本票沒有重新驗證，沿用該結論。

---

## 參考來源

- 官方 gpui：`gpui 0.3.0` tag commit [`531fd5d`](https://github.com/zed-industries/gpui/commit/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9)（[crates 目錄](https://github.com/zed-industries/gpui/tree/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates)、[examples](https://github.com/zed-industries/gpui/tree/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples)、[a11y 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/app/accessibility.md)、[input.rs](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui/examples/input.rs)）；main [`bcf01c8`](https://github.com/zed-industries/gpui/commit/bcf01c850af39599443207298e9d4623d6863056)；[`v0.3.0...main` compare](https://github.com/zed-industries/gpui/compare/v0.3.0...main)。
- 官方測試／headless：[testing 文件](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/docs/src/concepts/testing.md)、[`current_headless_renderer`](https://github.com/zed-industries/gpui/blob/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9/crates/gpui_platform/src/gpui_platform.rs#L109-L128)、main 的 [#282 Windows headless](https://github.com/zed-industries/gpui/pull/282) 與 [`gpui_visual_tests`](https://github.com/zed-industries/gpui/blob/bcf01c850af39599443207298e9d4623d6863056/crates/gpui_visual_tests/README.md)。
- GPUI Kit：[v1.0.0 repo](https://github.com/longbridge/gpui-kit/tree/9c586e3a6ee147841a75aed97a33dcc8f47a870f)、[workspace Cargo.toml](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/Cargo.toml#L51-L84)、[README](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/README.md)、[TESTING.md](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/kit/TESTING.md)、[`crates/base/README.md`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/README.md)；關鍵原始碼：[`component/src/lib.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/lib.rs)、[`number_input.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/input/number_input.rs)、[`dialog.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/dialog/dialog.rs)、[`focus_trap.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/base/src/focus_trap.rs)、[`theme/mod.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/theme/mod.rs)、[`alert.rs`](https://github.com/longbridge/gpui-kit/blob/9c586e3a6ee147841a75aed97a33dcc8f47a870f/crates/component/src/alert.rs)。
- 候選套件：crates.io [`gpui-component 1.0.0`](https://crates.io/crates/gpui-component/1.0.0)、[`gpui-kit 1.0.0`](https://crates.io/crates/gpui-kit/1.0.0)、[`gpui-base 1.0.0`](https://crates.io/crates/gpui-base/1.0.0)、[`bezel 0.3.0`](https://crates.io/crates/bezel/0.3.0)、[`ely-core 0.2.0`](https://crates.io/crates/ely-core/0.2.0)、[`arc-ui 0.4.0`](https://crates.io/crates/arc-ui/0.4.0)、[`gpui-deck 0.0.4`](https://crates.io/crates/gpui-deck/0.0.4)、[`gpui-cupertino 0.0.1`](https://crates.io/crates/gpui-cupertino/0.0.1)、[`gpui-form 0.13.0`](https://crates.io/crates/gpui-form/0.13.0)、[`gpui-ce 0.3.0`](https://crates.io/crates/gpui-ce/0.3.0)、[`gpui-pre 0.3.16`](https://crates.io/crates/gpui-pre/0.3.16)、[`gpui-fast 0.1.23`](https://crates.io/crates/gpui-fast/0.1.23)。
- Zed 的 GPL UI：[`crates/ui/Cargo.toml`](https://github.com/zed-industries/zed/blob/635c316ad0416d98d06e4d6f2262bb8b85fc6e43/crates/ui/Cargo.toml)；fanta 系列：[`fanta-gpui-ui`](https://crates.io/crates/fanta-gpui-ui)。
- 本專案：[`docs/spec/v1.md`](../spec/v1.md)、[`src/app/viewer.rs`](../../src/app/viewer.rs)、[`src/ui/theme.rs`](../../src/ui/theme.rs)、[`src/ui/strings.rs`](../../src/ui/strings.rs)；既有研究：#29、#30、#31、#32。
