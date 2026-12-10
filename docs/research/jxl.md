# JPEG XL（`jxl-oxide` 0.12.6）的整合邊界

> 對應 issue：[kotone-mygo/image-viewer#13](https://github.com/kotone-mygo/image-viewer/issues/13)（地圖 [#11](https://github.com/kotone-mygo/image-viewer/issues/11)「Rust 影像檢視器 v1.1 規格」）
> 調查日期：**2026-12-10**。版本、API、issue 狀態均為當日實際查詢 crates.io／docs.rs／上游 repo 與原始碼所得，非憑記憶。
> 分支：`research/jxl`（基底 `main` `52241a9`）。本文只研究事實與建議，決策留給 D1。
> 方法：crates.io registry API；下載 `jxl-oxide-0.12.6.crate` 與其 12 個子 crate 的原始碼逐行核對；GitHub repo／CI／issue；在本機（WSL2、i5-1235U、12 logical CPUs、7 GiB RAM、無 GPU）用 `jxl-oxide` 0.12.6 寫小型 probe 實測，並以 libjxl 0.13.0 `djxl` 當 baseline。量測 fixture 與方法見 §4.2，皆為 scratch 產物、未進版控。

---

## 0. TL;DR

1. **可以滿足 v1.1 的靜態 JPEG XL。** `JxlImage` → `render_frame(0)` → `Render::stream().write_to_buffer::<u8>()` 就是檔案到 RGBA8 的直路徑；alpha、ICC、EXIF、orientation 都有公開 API，**不需要**啟用 `image` feature。
2. **Orientation 是 JXL header 的一等欄位，不是 EXIF。** jxl-oxide 會把它套進 `stream()`；同一張圖的 Exif box 也常帶 orientation（實測 lossless JPEG transcode 兩者都是 6）。兩邊都套會**二次旋轉**。建議用 `stream()`（已轉正）＋ `Frame.orientation = Normal`，並忽略 EXIF 的 orientation tag。
3. **沒有 resize／reduced-resolution 解碼。** `RenderRequest.max_dimension` 與 `Quality::Fast` 對 JXL 完全無效；24 MP 就是全解再加 CPU resize。LF-only 1:8 解碼是上游 PR [#505](https://github.com/tirr-c/jxl-oxide/pull/505)，2026-12-10 仍未合併，不能算進 v1.1。
4. **24 MP 全解成本（本機、4-thread pool）**：render 約 0.50 s、含 RGBA8 轉換約 0.94 s；高熵 24 MP 約 0.66 s／1.10 s；RSS 約 560–590 MB。預設 12-thread global pool 反而較慢（0.60–0.67 s，高熵可到 1.5 s 以上）；單執行緒 1.5–2.2 s。libjxl 同檔 0.28 s／168 MB。
5. **動畫 JXL 的 API 支援「逐 keyframe render」**（`render_frame(i)`、`num_loaded_keyframes`、duration ticks），但沒有播放時鐘。v1.1 只做靜態時，**建議顯示第一格＋Warning，而不是 `Unsupported`**；`Unsupported` 會讓可看的檔案變成不可看，且要多寫偵測。
6. **資源上限要自己擋。** jxl-oxide 沒有 dimension cap；`AllocTracker` 只追蹤部分配置（上游明說 memory limits are not strict）。24 MP 的 tracked peak 在 550–600 MB 之間（550 MB 失敗、600 MB 成功）。`>375 MP` 必須在 render 前用 `width*height` 擋掉，OOM 對映 `ResourceLimit`。
7. **0.12.6 有已知 panic 與 OOM，不能假設「純 Rust 就不會炸」。** 已確認：noise synthesis 的合法尺寸 panic（[#501](https://github.com/tirr-c/jxl-oxide/pull/501)，未合併）、`render_loading_frame` 對 15-byte fuzz 輸入 panic（[#523](https://github.com/tirr-c/jxl-oxide/issues/523)，0.12.6 重現）、`jbrd` box 的 brotli 解壓無上限可 OOM（[#529](https://github.com/tirr-c/jxl-oxide/issues/529)，在 `open` 就發生且繞過 tracker）。App 的 `catch_unwind` 邊界已經足夠接住 panic，但**不要呼叫 `render_loading_frame`**。
8. **相容性與成本**：edition 2024、crates.io 無 `rust-version`；release 時 CI 用 Rust 1.95.0、main 現在用 1.100.1；本機 1.100.1 建置與 Windows-gnu `cargo check` 都過。MIT OR Apache-2.0。相對 main 的 `Cargo.lock` 新增 **16 個 crate**、約 **2.2 MB source／37.5k 行（含測試）**，clean release build 約 **22.8 s**（本機、12 threads）。維護者實質一人（666/700 commits），最新 release 2026-05-29，main 2026-12-05 仍有大量修正未發版。
9. **建議**：T0、預設編入（或 `jxl` feature 預設開）、精確 pin `=0.12.6`、共用 **4-thread** `JxlThreadPool`、`AllocTracker` 1.2 GB、CMYK → `Unsupported`、縮圖另訂預算（全解，24 MP 每張約 1 s）。

---

## 1. 版本與維護狀態（2026-12-10）

| 項目 | 事實 | 來源 |
|---|---|---|
| crates.io 最新版 | **0.12.6**，2026-05-29 發布，edition 2024，`MIT OR Apache-2.0` | [crates.io API](https://crates.io/api/v1/crates/jxl-oxide)、[crate 頁](https://crates.io/crates/jxl-oxide) |
| 下載量 | 3,815,752 次；近期 1,600,958 次 | 同上 |
| Repo | 477★、31 forks、40 open issues、訂閱 12 | [tirr-c/jxl-oxide](https://github.com/tirr-c/jxl-oxide) |
| 維護者 | `tirr-c` 666 commits；其餘貢獻者最多 26 | GitHub contributors API |
| 最新 commit | 2026-12-05（`jxl-modular: Fix palette size…` #531） | GitHub commits API |
| 最新 release | **2026-05-29**（0.12.6）；main 仍是 0.12.6，尚無 0.12.7 | [releases](https://github.com/tirr-c/jxl-oxide/releases) |
| 建置 CI | release tag 用 **Rust 1.95.0**；main 用 **1.100.1** | [tag CI](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/.github/workflows/ci.yml#L44)、[main CI](https://github.com/tirr-c/jxl-oxide/blob/main/.github/workflows/ci.yml) |
| 授權檔 | `LICENSE-MIT`、`LICENSE-APACHE` 都在 crate 內 | 下載的 0.12.6 `.crate` |

**判讀**：這是活躍但**單人維護**的專案；release 不頻繁（0.12.5→0.12.6 隔 8 個月，0.12.6 至今又 6 個月未更新），main 上 5–12 月有一批解碼／panic 修正尚未發版。對本專案的意義：**不要用 `main` git dependency**（不可重現、CI 與 Windows 測試會漂移）；pin `=0.12.6`，用 app 的 panic 邊界承擔已知問題。

---

## 2. 解碼 API：檔案 → `Frame`

### 2.1 最小路徑

```rust
// 1) 開檔：解析 container／image header／所有 frame header（不解像素）
let image = jxl_oxide::JxlImage::builder()
    .pool(pool.clone())                 // JxlThreadPool，建議共用 4 threads
    .alloc_tracker(AllocTracker::with_limit(1_200_000_000))
    .open(path)?;                       // 或 .read(reader)

// 2) 維度 gate（必須在 render 前）
let (w, h) = (image.width(), image.height()); // 已套 orientation
if (w as u64) * (h as u64) > 375_000_000 { return Err(ResourceLimit); }

// 3) 解碼 keyframe 0
let render = image.render_frame(0)?;

// 4) 輸出：stream() 已套 orientation；u8/u16/f32 都可
let mut stream = render.stream();
let channels = stream.channels() as usize; // 3=RGB, 4=RGBA 或 CMYK, 1/2=Gray
let mut raw = vec![0u8; (stream.width() * stream.height()) as usize * channels];
stream.write_to_buffer(&mut raw);
```

- `JxlImage::builder()`（[lib.rs L205](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L205)）；`open`（[L282](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L282)）與 `read`（[L237](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L237)）會把整個檔讀完、解析所有 frame header，但**不配置像素 buffer**。
- `render_frame(keyframe_index)`（[L710](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L710)）；`render_frame_cropped`（[L715](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L715)）。
- `Render::stream()`（[L1133](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1133)）回傳 interleaved、**已套 orientation** 的 view；`write_to_buffer` 支援 `u8`／`u16`／`f32`（[fb.rs L354](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/fb.rs#L354)、[L457–L463](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/fb.rs#L457-L463)）。
- 也有 `image_all_channels()`（[L1150](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1150)）與 `image_planar()`（[L1175](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1175)），回傳 `FrameBuffer`（f32、已套 orientation）。兩者都包含**所有 extra channels**（alpha、spot color），和 `stream()` 只含 color＋black＋alpha 不同；v1.1 建議用 `stream()`，語意最接近 `Frame`。
- `Render::color_channels()`（[L1204](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1204)）是**未套 orientation** 的 planar 資料，但型別是 `ImageBuffer`（F32/I32/I16），沒有公開的 un-oriented interleaved writer；要自行處理三個 variant，不建議 v1.1 走這條。

### 2.2 輸出格式、alpha

- `PixelFormat` 有 `Gray`／`Graya`／`Rgb`／`Rgba`／`Cmyk`／`Cmyka`（[L1007–L1055](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1007-L1055)）；alpha 由 image header 的 `ec_info` 決定（`pixel_format()`，[L565](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L565)）。
- Stream 的 channel 數：1=Gray、2=GrayA、3=RGB、4=RGBA 或 CMYK、5=Cmyka。**不能只看 channel 數判斷 RGBA**；要先用 `pixel_format().has_black()` 排除 CMYK。
- 實測 8 MP RGBA modular lossless：`PixelFormat::Rgba`、stream 4 channels、`write_to_buffer::<u8>` 直接得到 straight alpha 的 RGBA8。
- **關聯式 alpha（premultiplied）要注意**：JXL 的 alpha 可以是 associated；`ExtraChannelInfo::alpha_associated()` 可判斷（[jxl-image L345–L350](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-image/src/lib.rs#L345-L350)），但 `stream()` 不會替你反乘。實測的 PNG→JXL 是 unassociated；若遇到 associated alpha，adapter 應自行 unpremultiply，或 v1.1 先列 `Unsupported`。不要把「有 alpha」直接當成 straight alpha。
- 16-bit 來源：`write_to_buffer::<u8>` 會把整數/浮點樣本縮到 0–255；`u16` 可保留 16-bit，但 v1 契約是 RGBA8（§3.2、§4.7「16-bit 來源在 decode 就降成 8-bit」）。v1.1 JXL 用 u8 即可。

### 2.3 ICC 與色彩管理

- `original_icc() -> Option<&[u8]>`（[L538](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L538)）：**來源內嵌的 ICC**，沒有就 `None`。`rendered_icc() -> Vec<u8>`（[L547](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L547)）是「輸出色彩空間」的 ICC（enum encoding 也會合成一個），不是來源 ICC。`SourceMeta.icc_profile` 應用 `original_icc()`；不要拿 `rendered_icc()` 冒充來源。
- **輸出色彩空間 = `requested_color_encoding`**。預設是 image header 的 `colour_encoding`（enum）或內嵌 ICC 解析結果（[jxl-render L103–L150](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-render/src/lib.rs#L103-L150)）；XYB 圖會做 XYB→requested encoding 的 transform（[L891–L915](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-render/src/lib.rs#L891-L915)）。典型 sRGB 圖的 u8 輸出就是 gamma-encoded sRGB；若 header 是 linear 或 Display P3，輸出也會是 linear／P3，直接當 sRGB 用會偏色。
- 建議：**沒有內嵌 ICC 時**，在 render 前 `request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative))`，把 enum 色彩空間轉成 sRGB（純 Rust，不需 CMS；實測 sRGB 與 orientation-6 檔都成功）。**有內嵌 ICC 時**不要強制轉（任意 ICC 的轉換需要 `lcms2`／`moxcms`；預設 `NullCms` 會失敗），照 v1 既有政策「只保存 bytes、假設 sRGB」處理，並在 §4.7 記為已知限制。
- CMYK JXL：`PixelFormat::Cmyk/Cmyka`，輸出是 CMYK（4/5 channels）。要轉 RGB 需要 CMS；`jxl-oxide` 有 `lcms2`（C，Little CMS）與 **`moxcms`（純 Rust，只多 2 個 crate）** 兩個 feature（[moxcms.rs](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/moxcms.rs)）。v1.1 不做 ICC 轉換，**建議 CMYK → `Unsupported { detail: "CMYK JPEG XL" }`**；若 D1 要「可看 CMYK」，再加 `moxcms` feature（純 Rust、permissive），不要用 `lcms2`（C 依賴）。

### 2.4 錯誤型別、Send/Sync

- `pub type Result<T> = Result<T, Box<dyn Error + Send + Sync>>`（[L185](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L185)）——**沒有 typed error**。IO error 可 `downcast_ref::<std::io::Error>()`；OOM 是 `jxl_grid::OutOfMemory`（文字 "failed to allocate … byte(s)"），其餘只能當 `Corrupt`。若要做到乾淨的 `ResourceLimit` 對映，可加 `jxl-grid = "0.6"` 直接依賴做 downcast，或接受字串比對。
- 編譯期驗證：`JxlImage: Send + Sync`、`Render: Send`（本 probe 的 static assertion 通過），符合 `ImageSource: Send`，也可在 decode lane 之間移動。
- `JxlImage::open` 失敗可能是 IO、container、bitstream；`render_frame` 失敗可能是 incomplete frame／OOM／malformed。v1.1 的 `ViewerError` 對映建議：IO→`Io`、OOM→`ResourceLimit`、其餘→`Corrupt`，**不要**回 `Unsupported`（格式是支援的）。

---

## 3. EXIF 與 Orientation

### 3.1 jxl-oxide 給什麼

- `JxlImage::aux_boxes() -> &AuxBoxList`（[L617](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L617)）；`AuxBoxList::first_exif() -> Result<AuxBoxData<RawExif>>`（[aux_box.rs L344](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box.rs#L344)）。
- `AuxBoxData` 有 `Data`／`Decoding`／`NotFound`（[aux_box.rs L157–L201](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box.rs#L157-L201)）。用 `open`（整檔讀完）時會是 `Data` 或 `NotFound`；**不要對 `Decoding` 呼叫 `unwrap()`**（會 panic）。
- `RawExif` 的格式：box payload 的前 4 bytes 是 `tiff_header_offset`，`payload()` 回傳 offset 之後的 bytes，`tiff_header_offset()` 是 TIFF header 在 payload 內的位置（[exif.rs L47–L55](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box/exif.rs#L47-L55)）。餵給 `kamadak-exif` 前要取 `payload[offset..]`。
- Exif box 可能是 **Brotli 壓縮**（JXL container 的 `brob`）；`AuxBoxReader` 會解（[aux_box.rs L65–L120](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box.rs#L65-L120)）。實測 lossless JPEG transcode 的 Exif box 就是 Brotli。
- **jxl-oxide 不解析 EXIF，也不把 EXIF orientation 套進像素**；它只用 image header 的 `metadata.orientation`（[jxl-image L131](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-image/src/lib.rs#L131)）與 `Render::orientation()`（[lib.rs L1125](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1125)）。

### 3.2 實測：兩個 orientation 會同時存在

用 `fixtures/oriented-6.jpg`（EXIF orientation=6）做 lossless JPEG transcode：

```
jxlinfo:  8x4, Orientation: 6 (90 degrees clockwise), Brotli-compressed Exif metadata: 46 bytes
probe:    open -> JxlImage::width/height = 4x8
          render.orientation() = 6
          render.stream() = 4x8, 3 channels（orientation 已套）
          aux first_exif = 26 B, tiff_header_offset = 0, hex = 49492a0008000000010012010300010000000600000000000000
```

EXIF payload 是 `II*\0` + IFD0；tag `0x0112`（Orientation）值為 **6**。也就是說 **JXL header 與 Exif box 都說 6**。如果 adapter 用 `read_metadata()` 的 EXIF orientation 當 `Frame.orientation`，而像素又走 `stream()`，render 會再轉一次 = 轉 180°。

### 3.3 建議

1. **JXL 的 orientation 以 image header 為權威**；不要套 EXIF 的 orientation tag。
2. 用 `render.stream()`（jxl-oxide 已轉正），`Frame.orientation = Normal`、`Frame.width/height` = stream 的尺寸（也是 `JxlImage::width()/height()`），`SourceMeta.size` 同值。這是 §3.2「Frame 像素永遠是 source 方向」的**明示例外**：jxl-oxide 只提供已轉正的 interleaved stream，硬要保留 source 方向得自己拆 planar + 處理 F32/I32/I16，不值得。
3. EXIF 仍可讀來做未來的資訊面板；`raw_exif()` 回傳 `payload[offset..]` 的 TIFF block。JXL 是唯讀（§6.5.1），不需要為 Save As 正規化 EXIF。
4. `src/decode/metadata.rs::read_metadata()` 目前對所有格式都嘗試 `kamadak-exif` 的 `read_from_container`；JXL 不在 kamadak 支援清單，會白讀一次檔。v1.1 應在 `read_metadata` 對 `Format::Jxl` 直接回 default，由 JXL source 自己從 aux box 取 EXIF／ICC，避免「EXIF orientation 被誤用」與重複讀檔。

---

## 4. 縮放解碼與效能

### 4.1 沒有的 API

- **沒有 `resize`、沒有 reduced-resolution、沒有 `decode_at_scale`。** 解碼像素的公開 API 只有 `render_frame`、`render_frame_cropped`、`set_image_region`（crop）、`render_loading_frame`。`max_dimension`／`Quality::Fast` 對 JXL 沒有作用（`RenderRequest` 的欄位沒有任何對應）。
- **JXL container 的 preview frame 被丟棄。** `try_init` 會 parse preview header、跳過 preview frame bytes（[lib.rs L384–L410](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L384-L410)），沒有 API 取回；`metadata.preview` 只看得到尺寸。
- **LF-only 1:8 解碼不存在於 0.12.6。** 上游 issue #78 的第一項由 PR [#505](https://github.com/tirr-c/jxl-oxide/pull/505) 實作（`set_lf_only(true)`，VarDCT 1:8，alpha 填 opaque，跳過 restoration／patch／spline／noise／upsampling），2026-12-10 仍 **open、未合併**；不能依賴。
- **crop 可以少解，但不是縮放。** `set_image_region` 只解與 region 相交的 group；實測 24 MP 圖取中央 256×256：render 53–59 ms、RSS 15 MB（全解 0.6 s／560 MB）。這對 v2 的 **Tile** 很有價值，但對 256 px **Thumbnail** 沒用（thumbnail 要整張縮小，不是裁切）。

### 4.2 24 MP 全解實測

環境：WSL2（Ubuntu 26.04）、i5-1235U（2P+8E／12 logical）、7 GiB RAM、無 GPU、release build、每個 process 只解一次。fixture：

| fixture | 尺寸 | 檔案 | 內容 |
|---|---|---|---|
| `photo-24mp.jxl` | 6000×4000（24 MP） | 314 KB（0.105 bpp） | 由專案 `fixtures/photo-24mp.jpg` 用 cjxl 0.13.0 `-d 1 -e 7` 轉檔（VarDCT） |
| `noise-24mp.jxl` | 6000×4000 | 23.5 MB（7.8 bpp） | 合成高熵條紋＋雜訊（VarDCT），當 worst case |
| `gradient-8mp.jxl` | 3266×2449（8 MP） | 662 KB（0.66 bpp） | 專案 `fixtures/gradient-8mp.png` lossless（Modular、RGBA） |

| 路徑 | render | 含 RGBA8 轉換 | RSS | 備註 |
|---|---:|---:|---:|---|
| 24 MP photo，`rayon(Some(4))` | **0.50 s** | **0.94 s** | 560 MB | 建議組態 |
| 24 MP photo，預設 `rayon_global()`（12 threads） | 0.60–0.67 s | 1.20–1.23 s | 559 MB | 不穩定，容易受負載影響 |
| 24 MP photo，`JxlThreadPool::none()` | 1.5–2.2 s | 2.1–3.2 s | 559 MB | 不能單執行緒 |
| 24 MP noise，`rayon(Some(4))` | 0.66 s | 1.10 s | 587 MB | 高熵 worst case |
| 24 MP noise，global（12 threads） | 1.1–1.5 s | 2.2–3.0 s | 588 MB | 第一次 cold run 可到 3.0 s／6.0 s |
| 8 MP modular RGBA，global | 0.36–0.47 s | 0.74–0.85 s | 68 MB（HWM 128 MB） | lossless 不比 lossy 快 |
| 24 MP photo，libjxl 0.13.0 `djxl` baseline | — | **0.28 s** | 168 MB | C++／AVX2，參考用；只到 PPM，不含 pyramid／texture |
| 24 MP crop 256×256，global | **0.053 s** | 0.057 s | 15 MB | 只解相交 group |

**判讀**：

- v1.1 的「JXL 24 MP 首屏 ≤1.5 s」在本機**有機會達成**（0.94–1.1 s，不含 resize／pyramid／texture 上傳），但沒有太多餘裕；高熵圖或冷啟動會超過。這是 target 不是 gate（§4.5），WSL 數字只當 regression baseline。
- `photo-24mp.jxl` 的來源 JPEG 本身只有 704 KB／24 MP（低熵），所以 0.94 s 是**偏樂觀**的一端；實務照片的 decode 成本會落在 photo 與 noise 之間。
- 全解成本主要由像素數與熵決定，**與檔案大小不完全相關**：314 KB 的 24 MP 圖仍需 0.5 s render；不能拿檔案大小做「這張很快」的啟發式。
- `open` 本身很便宜：314 KB 檔 0.3 ms；23.5 MB 檔 38–116 ms（parse container／frame header，不含像素）。
- **RGBA8 轉換不是免費的**：`stream.write_to_buffer::<u8>` 在 24 MP 要 0.44–1.45 s，和 render 同量級；`image_all_channels()` 路徑有機會略快（24 MP photo 總計 ~1.0 s），但會帶入 spot color 等 extra channels，v1.1 不建議。
- **libjxl 仍快 3–4 倍**（0.28 s vs 0.94 s，且記憶體 168 MB vs 560 MB）。純 Rust 的價值是建置／授權，不是效能；spec 的數字要按 jxl-oxide 寫，不要按 libjxl 寫。

### 4.3 Thread pool

- 預設 feature `rayon` 讓 `JxlImage` 用 `JxlThreadPool::rayon_global()`（[lib.rs L187–L197](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L187-L197)），也就是 12 threads。實測**不一定最快**：global 0.60–0.67 s，專用 4 threads 0.50 s；高熵差更多（1.1–1.5 s vs 0.66 s）。推測是 2P+8E 的排程與 rayon global 的喚醒成本。
- `JxlThreadPool::rayon(Some(n))` 可建專用 pool；`with_rayon_thread_pool(Arc<rayon_core::ThreadPool>)` 可重用 app 的 pool（[jxl-threadpool L44–L97](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-threadpool/src/lib.rs#L44-L97)）。`JxlThreadPool` 是 `Clone + Send + Sync`，應**每個 process／lane 建一個共用 pool**，不要每張圖建一個。
- 建議 **4 threads**（本機 12 logical 的最佳點；不是硬性）。若 app 的 decode lane 已有 rayon pool，可直接包成 `with_rayon_thread_pool`，避免兩套 pool 互搶。

### 4.4 記憶體

- 24 MP 解碼 RSS 約 560–590 MB；`AllocTracker` 的 tracked peak 在 **550–600 MB** 之間：`with_limit(550 MB)` 在配置 96,000,028 bytes 時失敗，`600 MB` 成功。
- `AllocTracker` 只追蹤 jxl-grid 的配置，**不包含**輸出 `FrameBuffer`、`Vec<u8>`、brotli aux box；上游文件也明說「memory limits are not strict」（[integration/image.rs L18](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/integration/image.rs#L18)）。24 MP 用 `stream()` 路徑的 HWM 約 719–747 MB（含 72 MB raw + 96 MB RGBA8）；`image_all_channels()` 約 950 MB。
- 建議：`AllocTracker::with_limit(1_200_000_000)`（1.2 GB）＋ render 前 375 MP gate；OOM 對映 `ResourceLimit`。24 MP 會在 0.6 GB 內完成；約 48 MP 以上會開始被 tracker 擋下，這是可接受的 graceful failure（比 OOM abort 好）。
- **解完就 drop `JxlImage`／`Render`**：`Render` 持有 `Arc<ImageWithRegion>`，`JxlImage` 也持有 render cache；靜態 JXL 只需 Frame 的 RGBA8，不應把 560 MB 留到 pyramid 建完。

---

## 5. 動畫 JXL

### 5.1 API 事實

- 動畫資訊在 `ImageMetadata.animation: Option<AnimationHeader>`（[jxl-image L138–L140](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-image/src/lib.rs#L138-L140)）：`tps_numerator`／`tps_denominator`（每秒 ticks）、`num_loops`（0=無限）、`have_timecodes`（[L189–L199](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-image/src/lib.rs#L189-L199)）。
- `JxlImage::num_loaded_keyframes()`（[L623](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L623)）回傳已載入的顯示 keyframe 數；`render_frame(i)` 可以 render 任一 keyframe；`Render::duration()` 回傳該 frame 的 ticks（[L1119](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L1119)）、`keyframe_index()`、`name()`。
- **沒有播放時鐘／seek／loop 控制**；這些是 UI 的事。`image` 整合的 `JxlDecoder` 只 render keyframe 0，文件明說 animations「planned but not implemented yet」（[integration/image.rs L23](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/integration/image.rs#L23)）。
- v1.1 不做播放（地圖 out of scope），所以只需要 keyframe 0。

### 5.2 建議：顯示第一格，不是 `Unsupported`

- 動畫 JXL 的 keyframe 0 就是第一張顯示影格，`render_frame(0)` 正常；把它標成 `Unsupported` 會讓一個「可看」的檔案變成不可看，還要在 probe 階段多寫動畫偵測與拒絕路徑，使用者體驗更差。
- 建議 adapter：`frame_count = 1`、`delays = []`、`Capabilities.animation = false`，只解 keyframe 0；若 `metadata.animation.is_some()`，送一個 `Warning { code: "jxl_animation_first_frame" }`（或狀態列文字「動畫 JXL：僅顯示第一格」）。這和「v1.1 只做靜態」不衝突，播放留給動畫票。
- 若 D1 選擇 `Unsupported`，就必須在 `open` 時檢查 `animation.is_some()` 並回 `Unsupported { format: Jxl, detail: "animation" }`；不要解了第一格才假裝不支援。

---

## 6. 資源上限與惡意檔

### 6.1 維度與記憶體

- **jxl-oxide 沒有 dimension cap。** `SizeHeader` 的欄位可到 2^30 等級；image header parse 不會替你擋「65536×65536」。`check_size()`（app 的 375 MP gate）必須在 `render_frame` 前呼叫；`JxlImage::open` 只 parse header／frame header，不配置像素，所以在 `open` 後檢查即可（要更早，可用 `build_uninit` + `try_init` 只讀 header，見 [lib.rs L312–L454](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs#L312-L454)）。
- `AllocTracker` 的語意是「允許的 jxl-grid 配置上限」；超限回 `jxl_grid::OutOfMemory`，是 `Err` 不是 panic。適合對映 `ResourceLimit`。但它**不是**完整的記憶體上限（見 §4.4）。

### 6.2 已知 panic／OOM（0.12.6 實際狀態）

| 來源 | 觸發 | 對 v1.1 的影響 | 狀態 |
|---|---|---|---|
| [#501](https://github.com/tirr-c/jxl-oxide/pull/501) noise synthesis + 1-pixel-tall bottom group（例如 16×257、2968×3841） | 合法圖片、`render_frame` 路徑 | **會 panic**；少見但真實 | PR open，未合併；0.12.6 與 main 都受影響 |
| [#523](https://github.com/tirr-c/jxl-oxide/issues/523) `lf_frame[lf_level]` 越界 | 15-byte fuzz 輸入，`render_loading_frame()` | 若呼叫 loading path 會 panic；`render_frame(0)` 只回 `frame data is incomplete` | issue open；PR [#514](https://github.com/tirr-c/jxl-oxide/pull/514) open、未合併 |
| [#529](https://github.com/tirr-c/jxl-oxide/issues/529) `jbrd` box 的 brotli 解壓無上限 | **`JxlImage::open` 就 parse `jbrd`**（[aux_box/jbrd.rs L22–L28](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box/jbrd.rs#L22-L28)） | 惡意檔可用小 payload 造成大記憶體；繞過 `AllocTracker` | issue open；lossless JPEG transcode 的 JXL 通常有 `jbrd` |
| `FrameBuffer::new` 的 `width*height*channels` | 極端 dimensions | `expect("framebuffer dimensions overflow")` panic（[fb.rs L18–L34](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/fb.rs#L18-L34)） | 由 375 MP gate 預防 |
| `AuxBoxData::unwrap()` on `Decoding` | 串流中過早取 EXIF | panic（[aux_box.rs L191](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box.rs#L191)） | adapter 不要呼叫；用 `open` + match |
| `AuxBoxReader::ensure_raw/ensure_brotli` 的 `panic!()` | 不合法 box 順序 | 理論上可達（[aux_box.rs L59/L76](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box.rs#L59-L76)） | 靠 `catch_unwind` |

### 6.3 `catch_unwind` 邊界

- App 已經在三個地方包 `catch_unwind(AssertUnwindSafe(...))`：開圖（`src/app/engine.rs` L697）、換 frame（L885）、縮圖（L1044）；panic 會變成 `ViewerError::Internal { detail: "decoder panicked" }`。**這個邊界已經足夠**，JXL adapter 不需要再包一層（雙層只會讓錯誤訊息更模糊）。
- 注意 `catch_unwind` 只接 unwind；若 profile 改 `panic = "abort"` 或 allocator OOM abort，就接不到。因此 **375 MP gate + `AllocTracker` 仍是必要的**，不能只靠 catch。
- 建議 adapter **不要呼叫** `render_loading_frame`／`render_loading_frame_cropped`（partial decode 路徑是 #523 的觸發點），也不要用 `JxlDecoder` 的 `read_image_inner` 那條「沒有 keyframe 就 loading」的路徑（[integration/image.rs L231–L245](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/integration/image.rs#L231-L245)）。用 `open` 讀完整檔 + `render_frame(0)`。

### 6.4 Advisory

- RustSec **RUSTSEC-2026-0151**（CVE-2026-52834／GHSA-5pmv-rx8r-wmv5）：`jxl-grid < 0.6.2` 在 32-bit 平台因 `width*height` 整數溢位造成 OOB write；patched `>= 0.6.2`（[advisory](https://rustsec.org/advisories/RUSTSEC-2026-0151.html)）。
- `jxl-oxide` 0.12.6 對 `jxl-grid` 的要求是 `^0.6.2`（[Cargo.toml](https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/Cargo.toml)），本專案解析到 **0.6.2**，不受影響（且目標是 64-bit）。RustSec 沒有 `jxl-oxide` 本身的 advisory。
- 惡意檔風險等級：本專案是**本機檔案檢視器**（不是網路服務），風險主要是「開到壞檔時 App 不能 crash」；panic 已由 engine 接住，jbrd OOM 是一個會 bypass tracker 的記憶體路徑。若要更硬，可在餵給 jxl-oxide 前掃 container box、丟掉 `jbrd`（會失去 JPEG reconstruction，檢視不需要）——但這是額外程式碼，v1.1 未必值得。

---

## 7. 相容性與依賴樹

| 項目 | 結果 |
|---|---|
| Rust 版本 | crate **沒有 `rust-version` 欄位**；edition 2024。release tag CI 用 **1.95.0**；main CI 用 **1.100.1**；本機 `rustc 1.100.1` 建置成功，專案 `rust-version = "1.100"` 相容 |
| Windows | `cargo check --target x86_64-pc-windows-gnu` 對 `jxl-oxide` 0.12.6 通過（純 Rust，無 C） |
| 授權 | `MIT OR Apache-2.0`；子 crate 全部相同；`brotli-decompressor` BSD-3/MIT、`alloc-*` BSD-3、`rayon` MIT/Apache、`bytemuck` Zlib/MIT/Apache、`tracing` MIT → 全部 permissive，無 LGPL/GPL |
| 依賴樹 | 相對 main 的 `Cargo.lock` 新增 **16 個 package**：`jxl-oxide` + 12 個 `jxl-*`（bitstream／coding／color／frame／grid／image／jbr／modular／oxide-common／render／threadpool／vardct）+ `brotli-decompressor` + `alloc-no-stdlib` + `alloc-stdlib`；rayon/tracing 等本來就有 |
| Source 大小 | 13 個 jxl crate 合計約 **2.2 MB**、**37,512 行** Rust（含測試；crate 壓縮檔合計 324 KB） |
| 建置成本 | clean release build（本機、12 threads）**22.8 s wall／149.6 s user／430 MB peak** |
| 版本相容 | 若啟用 `image` feature，其 `image` 需求是 `0.25.8`（與專案 0.25 同 minor）；但本文建議**不要**啟用 `image` feature |
| 維護風險 | 單人維護（666/700 commits）、40 open issues、6 個月未 release；main 上有未發版的 panic 修正 |

**建議 dependency 寫法**：

```toml
jxl-oxide = { version = "=0.12.6", default-features = false, features = ["rayon"] }
```

為什麼 `default-features = false`：0.12.6 的 default 只有 `rayon`，這樣寫等於明確只要 rayon，避免未來上游把 `image`／`lcms2` 加進 default 時被動拉進來。**不要**開 `image`、`lcms2`；`moxcms` 只在 D1 決定支援 CMYK 時才開。

---

## 8. 縮圖（256 px）成本

- **沒有 scaled decode**（§4.1）：256 px thumbnail 的成本 = **24 MP 全解 + `fast_image_resize` 縮到 256 px + WebP 編碼**。以本機數字，24 MP photo 約 **0.94–1.2 s**（4-thread pool），高熵用 4-thread 約 **1.1 s**、用 12-thread global 可到 **2–3 s**；再加 resize／encode 約 20–50 ms。
- 縮圖 lane 目前是**兩個執行緒**（`src/app/engine.rs` 的 `thumb-lane-0/1`）；12 張首屏 JXL 若都未命中快取，理想上分成兩條約 **6–7 s**。但若兩條 lane 共用同一個 4-thread pool，總吞吐仍接近單張序列，實務會落在 **6–14 s**（12 × 0.94–1.2 s）之間；快取命中仍是 ≤5 ms。
- 快取命中仍是 ≤5 ms；重點是**未命中**的成本。v1 的「未命中 ≤300 ms（24 MP JPEG）」不能套到 JXL；v1.1 必須另訂 JXL 預算。
- 可選的緩解（給 D1）：
  1. 接受全解，訂「JXL 24 MP 縮圖未命中 ≤1.5 s／張、首屏 12 張 ≤12 s，UI 不得停頓 >50 ms」，並在 spec 註明比 JPEG 慢是 decoder 限制。
  2. 對 JXL 設較低的縮圖 pixel 上限（例如 >64 MP 只顯示格式圖示），避免 100 MP 的 4–5 s 卡頓；但這會讓部分檔案沒有縮圖，需在 DoD 寫清楚。
  3. 等上游 PR #505（LF-only 1:8）合併後再優化；v1.1 不要 vendor／fork。
- **不要**用 `max_dimension` 期待省成本；它對 JXL 是 no-op。**不要**用 container preview：jxl-oxide 已跳過它，沒有 API。

---

## 9. 建議（給 D1 的可貼參數）

### 9.1 格式表與 feature

- §4.2 JXL 列：`Tier T0`、`MIT/Apache`、`內建`、v1.1 `● 可看`；完成定義加「JXL magic（`FF 0A`／container `JXL ` box）已由 registry 認得；orientation 由 decoder 套用；EXIF／ICC 由 container 取」。
- **預設編入**（純 Rust、permissive、無系統依賴）。若要保持可關閉，加 `jxl` feature 且 **default = on**（與 `psd`／`raw` 的「純 Rust T1 feature 預設開」政策一致）；不要 default off，否則預設 build 的 v1.1 JXL 會變 `Unavailable`。
- §4.6 依賴表加：`jxl-oxide = "=0.12.6"`（T0，MIT/Apache）。
- §6.5.1 JXL 維持唯讀（不變）。

### 9.2 Adapter 契約值

```rust
SourceMeta {
    format: Format::Jxl,
    frame_count: 1,              // 動畫也只暴露第一格
    delays: vec![],              // 不播放
    orientation: Orientation::Normal, // 像素已由 jxl-oxide 轉正
    icc_profile: original_icc.map(|b| b.to_vec()), // Option<Vec<u8>>；沒有就 None
    capabilities: Capabilities {
        scalable_render: false,
        animation: false,
        multi_page: false,
        editable: false,
    },
    size: Size::new(image.width(), image.height()), // 已套 orientation
}
```

- `Frame { width, height, rgba8, orientation: Normal, icc_profile, delay: None }`；`width/height` = `stream.width()/height()`。
- `RenderRequest.max_dimension` 忽略；`quality` 忽略（JXL 無 Fast 路徑）。
- `ViewRequest::Fit/Tiles` 由 app 既有 pyramid 處理；JXL 不提供 scalable render。

### 9.3 解碼流程（建議寫進實作票）

1. `JxlThreadPool::rayon(Some(4))` 共用（或包 app 的 rayon pool）。
2. `JxlImage::builder().pool(pool).alloc_tracker(1_200_000_000).open(path)`。
3. `width*height > 375 MP` → `ResourceLimit`；`pixel_format().has_black()` → `Unsupported("CMYK JPEG XL")`。
4. 若 `original_icc().is_none()`，`request_color_encoding(srgb(Relative))`；有 ICC 就不強轉（v1 只存 bytes）。
5. `render_frame(0)`；`stream()` → `write_to_buffer::<u8>`；依 `PixelFormat` 展開成 RGBA8（Gray→RGB、GrayA→RGBA、RGB→RGBA、Rgba 直用）。
6. 取 `aux_boxes().first_exif()`（match `Data`／`NotFound`；`Decoding` 視為 None），`payload[offset..]` 存成 `raw_exif`。
7. 丟掉 `JxlImage`／`Render`，只留 RGBA8 + metadata。
8. 錯誤：IO→`Io`、OOM（文字 "failed to allocate" 或 `jxl-grid` downcast）→`ResourceLimit`、其他→`Corrupt`；panic 由 engine 接。
9. 動畫：`metadata.animation.is_some()` → 只 render keyframe 0，送 `Warning`。

### 9.4 需要 D1 決定的事

| 決策 | 建議 | 理由 |
|---|---|---|
| feature gate | 預設編入，或 `jxl` default on | 純 Rust T0、無系統依賴、建置只多 23 s |
| 動畫 JXL | 顯示第一格 + Warning | API 可行、UX 最好；`Unsupported` 要多寫拒絕 |
| CMYK | `Unsupported`，或加 `moxcms` feature | 不轉 ICC 是 v1 政策；moxcms 是純 Rust 的替代 |
| 記憶體上限 | `AllocTracker` 1.2 GB + 375 MP gate | 24 MP 用 0.6 GB；>48 MP graceful fail |
| 縮圖預算 | 全解，24 MP ≤1.5 s／張；首屏另訂 | 沒有 scaled decode；不要假裝有 |
| 大圖 JXL | 可接受 ~48 MP 以上 `ResourceLimit`，或另開票 | 1.5 GB decoded budget 與 tracker 的限制 |

---

## 10. 風險

| # | 風險 | 影響 | 緩解 |
|---|---|---|---|
| J1 | 0.12.6 已知 panic（noise #501）與 jbrd OOM（#529），且無新 release | 壞檔可能讓 decode 失敗或吃記憶體 | engine `catch_unwind`；375 MP gate；AllocTracker；必要時 strip `jbrd` |
| J2 | 無 scaled decode，24 MP 縮圖＝全解 | 首屏 12 張 JXL 縮圖約 6–14 s（取決於 pool 共用方式） | 另訂 JXL 縮圖預算；快取；限制超大檔縮圖 |
| J3 | 高熵 24 MP 含轉換 1.1 s（4 threads）～2–3 s（global），接近或超過 1.5 s target | 首屏可能超標 | 4-thread pool；接受 WSL 數字非 gate；必要時放寬 JXL target |
| J4 | 單人維護、6 個月未 release、40 open issues | 修正／安全性更新慢 | pin `=0.12.6`；追蹤 issue；不要用 main |
| J5 | orientation 雙重套用（JXL header + EXIF） | 圖片轉錯 90°/180° | 只信 JXL header；`Frame.orientation = Normal`；忽略 EXIF orientation |
| J6 | 無 typed error、`AllocTracker` 非嚴格 | 錯誤分類只能字串／downcast | 加 `jxl-grid` 直接依賴做 downcast，或接受字串比對 |
| J7 | CMYK／特殊 ICC 無 CMS | 顏色錯誤或 render 失敗 | CMYK → `Unsupported`；ICC 只存 bytes（v1 政策） |
| J8 | Windows 測試 | 純 Rust 應可；已 `cargo check` 過 | 實作票在 Windows 做一次 smoke |

---

## 11. 未驗證／待補

1. **沒有真的動畫 JXL fixture。** 動畫 API 是讀原始碼與 metadata 欄位確認的；沒有實際 encode 一個動畫 JXL 來驗 `render_frame(0)`／duration。建議實作票用 `cjxl` 或 upstream conformance 補一個。
2. **CMYK JXL 未實測**（沒有 CMYK JPEG/PNG fixture，環境沒有 PIL/ImageMagick）；`PixelFormat::Cmyk` 與 CMS 路徑是讀原始碼。
3. **Display P3／linear／內嵌 ICC 的 JXL 未實測**；`request_color_encoding(srgb)` 只在 sRGB 與 orientation-6 檔上驗證過。
4. **100 MP JXL 未實測**；記憶體與 tracker 上限是 24 MP 線性外推。
5. **縮圖端到端未實測**（decode + `fast_image_resize` + WebP cache）；12 張首屏的 6–14 s 是依 pool 共用方式的算術估計。
6. **jbrd OOM 的實際可達性與 strip 代價未驗證**；#529 是 issue 描述，我沒有做惡意檔 PoC。
7. **原生 Linux／硬體 GPU 的數字未量**；本文全部是 WSL2／CPU。
8. **上游 PR #505 何時合併未知**；若在 v1.1 實作前合併，縮圖與首屏策略可重評估。
9. **`moxcms` feature 對 CMYK 的實際輸出品質未驗證**；只確認依賴樹多 2 個 crate（`moxcms`、`pxfm`）。

---

## 12. 來源

**crates.io／版本**
- <https://crates.io/crates/jxl-oxide>、API：<https://crates.io/api/v1/crates/jxl-oxide>、deps：<https://crates.io/api/v1/crates/jxl-oxide/0.12.6/dependencies>
- docs.rs：<https://docs.rs/jxl-oxide/0.12.6>

**原始碼（tag `0.12.6`）**
- `JxlImage`／`JxlImageBuilder`／`render_frame`／`stream`：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/lib.rs>
- `ImageStream`／`write_to_buffer`／`FrameBuffer`：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/fb.rs>
- Exif／aux box：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box.rs>、<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box/exif.rs>
- `jbrd` 解析：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/aux_box/jbrd.rs>
- `image` 整合：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/src/integration/image.rs>
- `ImageMetadata`／orientation／animation：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-image/src/lib.rs>
- render／color transform：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-render/src/lib.rs>
- `AllocTracker`：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-grid/src/alloc_tracker.rs>
- `JxlThreadPool`：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-threadpool/src/lib.rs>
- magic constants：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-bitstream/src/consts.rs>
- `Cargo.toml`：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/crates/jxl-oxide/Cargo.toml>

**上游狀態／issue**
- repo：<https://github.com/tirr-c/jxl-oxide>；releases：<https://github.com/tirr-c/jxl-oxide/releases>；CI：<https://github.com/tirr-c/jxl-oxide/blob/0.12.6/.github/workflows/ci.yml>
- LF-only PR：<https://github.com/tirr-c/jxl-oxide/pull/505>（open，2026-12-10）；issue #78
- noise panic：<https://github.com/tirr-c/jxl-oxide/pull/501>（open）
- loading LF panic：<https://github.com/tirr-c/jxl-oxide/issues/523>；PR <https://github.com/tirr-c/jxl-oxide/pull/514>（open）
- jbrd OOM：<https://github.com/tirr-c/jxl-oxide/issues/529>
- RustSec：<https://rustsec.org/advisories/RUSTSEC-2026-0151.html>

**本專案**
- 契約：`docs/spec/v1.md` §3.2、§4.2、§4.5、§4.7、§6.5.1
- 375 MP gate：`src/decode/mod.rs` L19–L20
- catch_unwind：`src/app/engine.rs` L697、L885、L1044
- JXL magic：`src/decode/magic.rs` L38–L42
- EXIF：`src/decode/metadata.rs`

**Baseline**
- libjxl 0.13.0（2026-11-11）：<https://github.com/libjxl/libjxl/releases/tag/v0.13.0>；`djxl` 實測 6000×4000 0.28 s／168 MB（本機）
