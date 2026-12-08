# 原型：工具列與滑鼠可完成的檢視器操作（#6）

**這是拋棄式原型，不是產品程式碼。** 沒有測試、沒有持久化、錯誤處理只做到能跑。它的用途是讓作者用眼睛和手確認 v1 的佈局決策——那些決策之後會寫進 `docs/spec/v1.md`。

## 跑起來

```sh
cargo run -- samples
# 或指定任何目錄
cargo run -- /path/to/photos
```

第一次編譯要幾分鐘（eframe／wgpu／rfd）。WSLg 上會走軟體 Vulkan（lavapipe）。

## 操作

- `Alt+1`／`Alt+2`／`Alt+3`：preset A／B／C
- `Alt+T`：工具列樣式（固定頂列 → 精簡圖示列 → 浮動邊緣）
- `Alt+L`：目錄清單（左欄 → 膠卷 → 抽屜）
- `?`：快捷鍵與滑鼠入口對照表（也是「每個鍵盤動作都有按鈕」的稽核面）
- 底部原型切換列可點、可拖、可收合；裁切模式下會自動收起

## 三個 preset 與兩個獨立軸

| Preset | 工具列 | 目錄清單 |
| --- | --- | --- |
| A | 固定頂列（會自動換行） | 左側固定縮圖欄 |
| B | 精簡圖示列＋「更多」 | 底部膠卷 |
| C | 浮動邊緣控制 | 覆蓋式抽屜 |

工具列與清單可以分開換，所以能直接測「B 的膠卷配 C 的浮動控制」。呈現方式還有三段（短標籤／短標籤＋繁中／只有繁中），縮圖密度 S／M／L。

> 短標籤刻意用 ASCII（`Open`、`R>`、`Crop`…）而不是圖示字型：圖示字形在內嵌字型下不保證存在，原型不想花時間驗證覆蓋率。

## 這個原型刻意不做

- **pyramid／tiling／真正的 decode lane**：樣本直接套 `max_texture_side`（這台機器是 2048）縮圖上傳。大圖的真實行為由 #4／#5 的分塊架構負責，不在本原型。
- **另存新檔真的寫檔**：只驗按鈕的啟用狀態。
- **設定持久化**：每次啟動都回到預設。
- **PDF 換頁、影片播放控制**：等 #7 的里程碑切分。
- **右鍵選單、redo、fit width、鏡像**：v1 不做或留待其他票。

## 開發用環境變數

截圖與初始狀態用，正常操作不需要：

- `PROTO_SCREENSHOT=/path.png`：啟動 2.5 秒後截圖並關閉視窗
- `PROTO_PRESET=A|B|C`、`PROTO_OPEN=1`（自動開第一張）、`PROTO_CROP=1`（直接進裁切）、`PROTO_DEMO=1`（旋轉＋裁切一次，驗 Edit→Undo）、`PROTO_CHEAT=1`、`PROTO_SETTINGS=1`

## 素材

- `assets/NotoSansTC-subset.ttf`：Noto Sans TC 一級字子集，OFL，見 `assets/OFL.txt`。
- `samples/`：picsum.photos（Unsplash 授權）的實照，加上程式生成的透明 PNG 與兩張寬幅 PNG；檔名刻意有長繁中名稱，用來測截斷。
