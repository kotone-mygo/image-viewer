# 影像檢視器

一個 Linux 優先、個人使用的 Rust 影像檢視器；只假設 sRGB、單視窗，規格見 `docs/spec/v1.md`、`docs/spec/v1.1.md` 與 `docs/spec/v1.2.md`。

## Language

> 「Backend」不單獨使用：解碼用 **ImageSource**／**Decoder**，顯示用 **Renderer**，只有指圖形 API 時才寫「wgpu backend」。

**ImageSource**:
使用者開啟的影像來源；能回答「有幾格」並依索引產出 **Frame**。單張圖、動畫、多頁文件都是 ImageSource。
_Avoid_: backend, source, file

**Decoder**:
把某種格式變成 **Frame** 的具體實作；一個 **ImageSource** 背後就是一個 Decoder，依賴形態用 **Tier** 分級。
_Avoid_: backend, codec, format handler

**Frame**:
管線的最小完整影像單位：一張點陣，加上它的 **Orientation** 與色彩中繼資料。
_Avoid_: image, bitmap, picture

**Orientation**:
**Frame** 內建的 EXIF 方向中繼資料；顯示時自動套用，使用者不直接編輯。
_Avoid_: rotation, angle, transform

**Page**:
多頁文件（PDF、多頁 TIFF）中的一格；由 **ImageSource** 依請求尺寸 render 出來，而不是隨時間播放。
_Avoid_: sheet, slide

**Animation**:
多格 **Frame** 的 **ImageSource**；由 UI 依各格延遲推進，可播放與暫停。與 **Playback** 不同：沒有音訊、沒有 seek。
_Avoid_: playback, animated video, player

**Still**:
只有一格、不隨時間推進也不換頁的 **ImageSource**；**Animation**、多頁文件（PDF、多頁 TIFF）與影片 **Playback** 都不是 **Still**。
_Avoid_: static image, still frame, still image

**Playback**:
影片的播放工作階段（play／pause／seek／volume）；不是 **ImageSource**，因為它有自己的時鐘與音訊。
_Avoid_: video source, player

## 影像管線

**View render**:
目前視圖尺寸的像素成品；由 **Decoder** 依請求尺寸產生，換圖、換頁或視圖改變即失效。
_Avoid_: level, mip, bitmap cache

**Prepared neighbour**:
預取產生、可在換圖時直接採用的 **View render**；與來源檔的 mtime 與大小綁定。
_Avoid_: preview cache, preload

**Scaled decode**:
**Decoder** 依請求尺寸直接產出較小點陣的能力；JPEG 的 reduced IDCT 與 PDF／SVG 的按需 render 都算。
_Avoid_: downscale, thumbnail trick

**Streaming decode**:
逐列或逐 chunk 解碼並即時縮小，不持有整張全解析度點陣。
_Avoid_: strip decode, chunked decode

**Tile**:
**View render** 超過 texture 或上傳上限時切出的 512² 顯示單位，可獨立上傳與丟棄。
_Avoid_: chunk, block

## 執行

**Decode lane**:
唯一負責解碼與建立 **View render** 的工作執行緒；一次只處理一張圖。
_Avoid_: decode pool, decoder thread

**Thumbnail lane**:
專門產生目錄縮圖的工作執行緒；不與 **Decode lane** 共用運算池。
_Avoid_: thumbnail worker

**Generation**:
每換一張圖就遞增的取消記號；worker 在檢查點比對它，過期的工作丟棄結果。
_Avoid_: epoch, cache version

## 會期

**Session**:
從啟動到關閉的期間；**Edit history**、**Undo** 與 **Selection** 都不跨 **Session**。
_Avoid_: run, instance, 工作階段

## 顯示

**Renderer**:
把 **Level**／**Tile** 變成 texture 並畫到畫面的那層；唯一碰 egui 與 wgpu 的地方。
_Avoid_: backend, view

**Fit**:
把整張影像縮到視窗內的顯示模式；視窗大小改變時重算。
_Avoid_: fit-to-window, 縮放至視窗, 適應螢幕

**Actual Size**:
1 影像像素對 1 裝置像素的顯示模式，介面標示「100%」。
_Avoid_: 原始大小, 1:1

**Thumbnail**:
目錄清單用的縮圖，由 **Thumbnail lane** 產生。
_Avoid_: preview, icon

## 編輯

**Edit**:
會期內對目前影像的一筆非破壞性幾何變更，v1 只有 **Rotation** 與 **Crop**；依序進入 **Edit history**，**Save As** 時才寫入檔案。
_Avoid_: change, modification, operation

**Edit history**:
目前 **Still** 在會期內依序套用的 **Edit** 清單；**Undo** 沿著它往回退。
_Avoid_: undo stack, op stack, history

**Rotation**:
把影像轉 90° 整數倍的 **Edit**；與 **Orientation** 不同，它不是中繼資料，**Save As** 時才寫進像素。
_Avoid_: orientation, angle, transform

**Crop**:
框出影像子矩形的 **Edit**；非破壞性，**Save As** 時才寫進像素。
_Avoid_: trim, cut, crop box

**Selection**:
裁切模式中尚未套用的矩形；套用後才成為 **Crop**。
_Avoid_: crop box, marquee, rect

**Undo**:
把最近一筆 **Edit** 從目前畫面復原；範圍限於本會期的 **Edit history**，不含檔案本身的歷史。
_Avoid_: revert, rollback

**Save As**:
把目前 **Still** 的 **Edit history** 寫成新檔案的動作；v1 只輸出 JPEG 或 PNG，是唯一會寫出影像檔的指令。
_Avoid_: save, export, 儲存, 存檔

## 依賴

**Tier**:
依賴形態的分級：T0 純 Rust 內建、T1 feature gate 的純 Rust、T2 動態庫、T3 子行程、T4 串流。
_Avoid_: dependency class, feature group
