# GPUI 垂直切片原型（wayfinder ticket #42）

> **拋棄式原型，不是產品程式碼。** 沒有 Engine／Decoder、沒有測試、沒有持久化，也不應該合併進 `main`。目的只有一個：用已定案的 `gpui`／`gpui_platform` 0.3.0 與 `gpui-base` 1.0.0，在 WSLg 真實視窗上回答「gpui 能不能承接影像檢視器的 UI 層」。

## 問題

- **元件層**：gpui-base 的 dialog／focus trap、checkbox、select、input、virtual list，加上自建的 toolbar／status／banner，能不能套用本專案的深色配色、內嵌 Noto Sans TC、12／14／16 字級，做出可用的設定 modal、目錄清單與裁切列？
- **影像層**：`RenderImage`＋canvas（研究建議的路線 A）能不能在 WSLg 顯示本專案解碼的圖片，承接 Fit／Actual Size／縮放／平移、512² tile、透明棋盤格與 crop overlay 拖曳？
- **決策價值**：如果可行，後面缺的只是產品化工作（anchored popup、focus ring、完整拖曳數值欄位、真正的 Engine 接線、效能／VRAM 記帳）；如果撞到硬限制，現在就應該在 #37／#38 的架構票裡改道。

## 怎麼跑

從這個 branch 的根目錄：

```sh
./prototype/gpui-slice/run.sh
# 也可以指定資料夾（jpg／jpeg／png）：
./prototype/gpui-slice/run.sh /path/to/images
```

- `run.sh` 會優先重用主 repo `.worktrees/_scratch` 裡研究時期已經編好的 gpui 依賴；沒有那個 cache 時會在這個 branch 的 scratch 目錄建置，第一次需要網路與數分鐘。
- 需要 gpui 0.3.0 的 Linux 系統開發套件（`libxkbcommon`、`libxcb`、fontconfig、Wayland／X11、Vulkan／GL）。這台機器的 WSLg 已經具備。
- 依賴 pin：`gpui-kit = "=1.0.0"`，`default-features = false`，features `gpui-pre`、`x11`；實際拉進 `gpui`／`gpui_platform` 0.3.0 與 `gpui-base` 1.0.0。`Cargo.lock` 有提交在 branch。
- WSLg Wayland 上視窗**沒有標題列**（GPUI 不畫 client-side title bar）。用 Windows 工作列或 `Alt+F4` 關閉。

## 操作

| 區域 | 操作 | 行為 |
| --- | --- | --- |
| 工具列 | 點按鈕 | `Open`、`R>`、`R<`、`?` 只顯示「原型未接上」狀態；`Undo`／`Save` 一律停用；其餘有接線 |
| 工具列 | `Crop`／`C` | 進入裁切模式（上方換成裁切列） |
| 目錄清單 | 點擊列／← → | 換圖；選取變更時自動捲動讓目前影像的列可見；目前清單用 `v_virtual_list`，9 個範例檔 |
| 目錄清單 | 滑鼠滾輪 | 捲動清單本身（與畫布縮放分開） |
| 畫布 | 左鍵或中鍵拖曳 | 平移 |
| 畫布 | 雙擊 | Fit ↔ Actual Size |
| 畫布 | 滾輪 | 以游標為中心縮放（目前每個 GPUI scroll 單位乘 1.1；見下方備註） |
| 畫布／鍵盤 | `F`／`1`／`+`／`-` | Fit／Actual Size／放大／縮小 |
| 裁切 | 影像上拖曳 | 建立新選取範圍 |
| 裁切 | 拖曳選取範圍內部／八個把手 | 移動／調整大小 |
| 裁切 | 水平拖曳 `X`、`Y`、`W`、`H` 字母 | 改數值（每 2 點 1 單位） |
| 裁切 | 點 `X`／`Y`／`W`／`H` 數字後打字 | 直接編輯（`InputState` 的 Change 事件即時更新 selection） |
| 裁切 | `Enter`／`套用`、`Esc`／`取消` | 套用離開（原型只顯示狀態，不真的裁切像素）／放棄 |
| 設定 | `Ctrl+,`／`Set` | 開設定 modal；`Esc`、右上 `×`、右下 `關閉`、點 backdrop 都可關閉 |
| 設定 | select、checkbox | 清單密度、按鈕呈現、字級、顯示清單、顯示隱藏檔、重設為預設；select 的選項是可點擊的 inline menu |
| 橫幅 | `B`（原型額外鍵）／`×` | 顯示／隱藏示範用錯誤 banner（「無法開啟」樣式） |

- `F11` 是全螢幕（`window.toggle_fullscreen()`），但沒有在 WSLg 上特別驗證。
- 設定頁的「字級」會改自繪文字；base 元件（尤其 `Input`）內部有些尺寸來自 theme tokens，尚未全部對齊。
- 設定頁的 select 是 inline menu，不是 anchored popover：展開時下面的列會被推開（modal 高度固定 430 px，top 不會跳動）。
- 目前只有固定頂列＋左側 rail；工具列樣式、清單位置（膠卷／抽屜）、比例選擇、快捷鍵說明 modal、開檔／另存、實際套用裁切都還沒接。
- 檔案載入是同步的、而且沒有 Engine；這只是 UI 原型，不能拿來量真正的 decode／記憶體成本。

## 在 WSLg 上實際看到什麼

2026-12-15，同一台機器的 WSLg：Wayland compositor、llvmpipe（Vulkan，軟體）、1280×800 視窗、沒有標題列。用 Windows 端的 `tools/proto-win.ps1` 對真實視窗送鍵盤／滑鼠並截圖，不是 headless test。

- 9 個樣本圖全部載入；3000×2000 切成 24 個 512² tile，4000×900 切成 16 個；Fit 與 Actual Size 都沒有看到明顯的 tile 接縫。
- 透明 PNG 的棋盤格只透過有 alpha 的區域透出；深／淺棋盤格在透明度漸層區正常混合。
- 點目錄清單、← →、Fit／Actual Size、拖曳平移、雙擊、滾輪縮放都可用。
- 目錄清單可用滑鼠滾輪捲動；用 ← → 選到原本在可視範圍外的第 9 張時，清單會自動捲動讓選取列可見。
- `Ctrl+,` 開設定 modal；點 checkbox 會切換且 modal 留在原地；點 select 展開、點選項會更新值（實測 M→S，左側清單高度跟著變）；`Esc` 先收 select、再關 modal。
- 開設定 modal 後按一次 `Tab`、再按 `Space`，modal 關閉（鍵盤焦點確實進到 modal 裡的按鈕）；但沒有逐站驗證 Tab／Shift+Tab 循環或焦點還原。
- 裁切模式：`C` 進入後 Fit 重設、selection 出現；拖曳影像建立新範圍（X/Y/W/H 欄位同步 205/267/1426/998）、拖右下把手改尺寸（W/H 欄位同步）、拖 `X` 字母改 X（205→255）、點 X 輸入 800 後 selection 跟著移動；`Esc` 取消、`Enter` 套用。
- `B` 顯示 banner、`×` 關閉。
- **靜止探測**（debug build、WSLg、llvmpipe；程式每 5 秒記錄一次）：連續 35 秒沒有輸入時

  ```text
  [07:13:03Z] idle probe: renders=30 (+0) cpu_ticks=888 (+0)
  [07:13:08Z] idle probe: renders=30 (+0) cpu_ticks=888 (+0)
  ...
  [07:13:38Z] idle probe: renders=30 (+0) cpu_ticks=888 (+0)
  ```

  這代表在這段時間內 GPUI 沒有重繪、process CPU ticks 也沒有增加。這只是 UI 原型的粗略觀察，不是正式效能數據。
  完整片段見 [`notes/wslg-idle-probe.log`](notes/wslg-idle-probe.log)。

### 截圖

| 檔案 | 內容 |
| --- | --- |
| [01-fit.png](screenshots/01-fit.png) | 深色外殼、固定工具列、左側 virtual list、主畫布、狀態列；預設 14 px、短標籤、density M |
| [02-settings.png](screenshots/02-settings.png) | 設定 modal（gpui-base `Dialog`＋`DialogPopup`、checkbox、select） |
| [03-settings-select-open.png](screenshots/03-settings-select-open.png) | 清單密度 select 展開（inline menu） |
| [04-settings-density-s.png](screenshots/04-settings-density-s.png) | 選 S 後：值更新、清單 row 高度縮小 |
| [05-crop.png](screenshots/05-crop.png) | 裁切模式：X/Y/W/H 欄位、selection／把手、dim、藍邊 |
| [06-transparent-checker.png](screenshots/06-transparent-checker.png) | 透明 PNG 與棋盤格 |
| [07-tiled-actual-size.png](screenshots/07-tiled-actual-size.png) | 4000×900 在 Actual Size（100%）以 tile 顯示 |
| [08-banner.png](screenshots/08-banner.png) | 自建錯誤 banner |
| [09-list-auto-scroll.png](screenshots/09-list-auto-scroll.png) | 用 → 選到第 9 張後，清單自動捲動讓選取列可見 |

樣本照片取自 `prototype/ui-layout` 分支的 `samples/`（picsum.photos／Unsplash 的測試素材，只用於原型）。

## 撞到什麼、哪些要自己做

- **`Dialog` 的 popup 一定要 occlude**：base `Dialog` 的 backdrop 會接住沒有被 occlude 的滑鼠事件。第一版用一般 `div` 當 popup，點 modal 裡的 checkbox 會落到 backdrop、把 modal 關掉；改包 `DialogPopup`（`.occlude()`）才正確。這是一個很容易在正式實作重犯的坑。
- **`gpui-base::Select` 只有行為與 a11y，沒有 trigger／定位層**：它需要應用自己畫 trigger 與 popup。原型把 menu 放在 Select 的 normal flow 裡（inline），所以展開時下方內容會被推開；正式實作需要 anchored overlay（`Popup`／`Positioner` 或 `deferred`＋trigger bounds），並補上鍵盤選項導覽。
- **沒有內建可拖曳數值欄位**：`Input` 可以打字，但 `NumberInput` 沒有 egui `DragValue` 的手勢。原型把整個欄位拆成可拖曳的字母標籤＋`Input`；正式版要讓整個數值區域可拖曳，或至少用 pointer capture 取得一致的拖曳體驗。
- **base 元件的 focus 外觀要自己做**：`Button`／`Checkbox`／`Select` 有 focus handle／tab stop，但沒有預設 focus ring；原型也沒有補，所以鍵盤焦點看不到。上面只做了「Tab 後 Space 關閉 modal」的粗測；完整的 focus trap、逐站 Tab 循環與焦點還原仍需要正式實作與測試。
- **清單捲動與自動 reveal**：`v_virtual_list` 本身可用滾輪捲動；原型用 `VirtualListScrollHandle::scroll_to_item(..., ScrollStrategy::Nearest)` 在換圖時把選取列拉進視野。現行的 egui 版其實已經有 `scroll_to_selection`（設定垂直 offset 讓選取列出現，位於清單靠上約 80 px）；這是原型先前漏掉的 parity，不是新功能。**決策：正式版採用 Nearest（只在選取列看不見時才捲動），不沿用現行版固定把選取列放到靠上的 offset。** 原型沒有畫可視 scrollbar，正式版要用 base `Scrollbar` 補上。
- **滾輪單位要和規格對齊**：在這台 WSLg 上，兩次滾輪 notch 讓 26% 變成 47%，比規格的每 notch 1.1× 大很多；GPUI 的 `ScrollDelta` 單位需要正規化，不能直接把 lines 當成 1。
- **GPUI 影像層**：`RenderImage` 可以吃 CPU BGRA、以 `paint_image` 畫任意 bounds 並依 canvas clip；沒有可變 texture handle、adapter texture 上限或 VRAM 查詢；tile 與預算仍是 app 自己的帳。原型用「每張圖預先切 512² tiles＋每個 tile 一個 `RenderImage`」驗證了路線，但沒有做淘汰、adapter 極限或大圖記憶體 gate。
- **WSLg Wayland 沒有標題列**：與研究一致。這在正式版是已接受的限制。
- 其他沒有覆蓋的：IME、無障礙樹、拖放／剪貼簿、Windows 測試建置、X11、原生 Linux、硬體 GPU、完整 19 個 Command、rfd 對話框、動畫、真的編輯歷史與裁切結果。

## 檔案

- `src/main.rs`：進入點、字型、主題、idle 探針。
- `src/images.rs`：樣本圖解碼、512² tiles、112 px 縮圖（BGRA `RenderImage`）。
- `src/app.rs`：UI 狀態機、工具列、virtual list、設定 modal、裁切模式、canvas 繪製與互動。
- `tools/proto-win.ps1`：從 Windows 端找 WSLg 視窗、截圖、送鍵盤／拖曳／滾輪的測試工具（不是產品工具）。
- `run.sh`：一鍵啟動；重用 scratch cache。
- `notes/wslg-idle-probe.log`：靜止探測的原始 log 片段（含 compositor／adapter 行）。
- `screenshots/`：上表的 WSLg 截圖。
