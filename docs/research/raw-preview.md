# RAW 預覽：`rawler` 0.8 的 preview-only 路徑

> 對應 issue：[kotone-mygo/image-viewer#18](https://github.com/kotone-mygo/image-viewer/issues/18)（地圖 #11「Rust 影像檢視器 v1.1 規格」）
> 調查日期：**2026-12-10**。版本號取自 crates.io registry API、GitHub API 與下載解開的 `rawler-0.8.0.crate` 原始碼；效能與建置數字是當日在本機（WSL2、無 GPU）實測。
> 方法：只採 primary sources（crates.io、`rawler` 原始碼、image-rs 原始碼、專案內的上游 README 與 GitHub issue）。凡屬工程判斷而非查證事實，會標示「工程判斷」。
> 相關文件：[`decoder-matrix.md`](./decoder-matrix.md)（#3，本檔沿用其 §5.1 的結論並補上實作細節）、`docs/spec/v1.md` §3.2／§4.2／§4.5／§4.7／§7.1 R5。

---

## 0. TL;DR

1. **preview-only 可行，而且不需要 demosaic**：`rawler::get_decoder(&RawSource)` 拿到 `Box<dyn Decoder>`，再呼叫 trait 的 `preview_image()` → `Result<Option<DynamicImage>>`。這條路徑只讀檔內嵌的 JPEG／TIFF strip，不動 CFA。
2. **`RawImage` 沒有 preview 欄位**。preview 在 `Decoder` trait 上（`src/decoders/mod.rs:356`），不是 `RawImage::preview`。#3 研究裡「`rawler` 有 `preview_image()`」是對的，但「`RawImage::preview`」這樣的 API 不存在，實作票不要照那個名字寫。
3. **沒有 preview 時回 `Ok(None)`，不是 `Unsupported`**。而 crate 內建的 helper `analyze::extract_preview_pixels()` **會靜默 fallback 到完整 develop**（`analyze.rs:224` → `extract_full_pixels` → `raw_to_srgb` → demosaic）。檢視器**絕對不要用那組 helper**，要自己呼叫 `preview_image()`，把 `None` 映射成自己的 `Unsupported`。
4. **0.8.0 的 preview 覆蓋是「九個 decoder 有、其餘沒有」**：ARW／CR2／CR3／DNG／NEF／PEF／RAF／RW2／TFR 有 `preview_image`；**ORF（Olympus／OM System）、NRW（Nikon Coolpix）、SRW（Samsung）、CRW、MRW、IIQ、KDC／DCR／DCS、ERF、MEF／MOS、X3F、ARI、QTK** 一律 `Ok(None)`。ORF 是這裡面最痛的一個（Olympus／OM 在資料庫裡共 69 台）。`3FR`／`FFF` 沒有專屬 decoder，但 `Make = Hasselblad` 會走有預覽的 TFR（未實測）。
5. **上游 main 已經補了 ORF 與 SRW 的 preview，也拿掉了「未知機型不能取 metadata／preview」的限制，但 2026-12-10 為止都沒有 release**（最新 tag 仍是 v0.8.0，2026-08-30）。這件事直接決定 v1.1 要嘛接受「ORF 沒有預覽」，要嘛等新 release。
6. **純 Rust 確認**：103 個 crate 的依賴樹裡沒有任何 `-sys`／`cc`／`bindgen`／`cmake`／`pkg-config`，也沒有 runtime `.so`（`libjxl` 是上游 main 才加的、給 JXL **編碼**用的可選 runtime 載入，0.8.0 沒有）。spec 說「`raw` 純 Rust T1」成立。
7. **成本實測**：冷 release build 78 s wall／681 s CPU／peak RSS 1.02 GiB；strip 後二進位 **7.45 MB**（同一個 binary 只帶 `image`＋jpeg 時是 0.72 MB，差 **+6.7 MB**）。24 MP 內嵌預覽的 JPEG 解碼＋轉 RGBA8 實測 **約 110–190 ms**，遠低於 500 ms；但 **100 MP 機身**（GFX100 等）若也有 full-size preview，會超出。
8. **建議**：v1.1 用 `rawler = "=0.8.0"`＋feature `raw`（預設開）走 preview-only，明確列出「有預覽」的九個格式家族，其餘回 `Unsupported` 並寫進 §4.7；**永不在 v1.1 fallback 到 develop**。詳細可貼參數見 §8。

---

## 1. 版本快照（2026-12-10 查詢）

### 1.1 本次查證的 crate

| Crate | 最新版 | 發布日 | License | rust-version | 備註 |
|---|---|---|---|---|---|
| **`rawler`** | **0.8.0** | 2026-08-30 | **LGPL-2.1** | 1.89（edition 2024） | [dnglab/dnglab](https://github.com/dnglab/dnglab)；293,791 downloads；最新 tag 就是 v0.8.0 |
| `rawloader` | 0.37.2 | 2026-08-15 | LGPL-2.1 | 無宣告 | 387★；`RawImage` **無 preview**（#3 已證） |
| `zenraw` | 0.3.0 | **2026-12-09** | **AGPL-3.0-only OR LicenseRef-Imazen-Commercial** | **1.93** | 4★；無 preview API |
| `libopenraw` | 0.4.0-alpha.13 | 2026-09-18 | **LGPL-3.0-or-later** | 1.85 | 永遠 alpha；GNOME glycin 的 RAW backend |
| `libraw-rs` | 0.0.4 | 2021（停滯） | MIT（wrapper） | — | 勿用（#3 已判） |

### 1.2 `rawler` 0.8.0 的依賴形狀（`cargo tree`，同一個 probe crate）

- 正常依賴樹 **103 個 crate**。
- 直接依賴裡跟本專案會**版本合流**的兩個：`image 0.25`（`default-features = false, features = ["jpeg"]` → 解析到 **0.25.10**，與 v1 相同）、`jxl-oxide 0.12.2`（→ **0.12.6**，與 v1.1 JXL 票要用的版本同一個 minor）。**不會出現兩份 `image`／兩份 `jxl-oxide`。**
- 其他：`rayon`、`memmap2`、`chrono`、`serde`、`toml`、`uuid`、`zerocopy`、`bitstream-io`、`multiversion`、`weezl`、`libflate`、`md5`、`backtrace`、`thiserror 2`。
- feature 只有三個：`clap`（它的 CLI bin 用）、`inspector`（除錯）、`rawdb`（拉 `ureq`＝**會連網**）。**不要開 `rawdb`。** 沒有任何 feature 能把 demosaic 切掉——`raw` 這個 Cargo feature 包的是**整個 crate**。
- `cargo tree | grep -E "-sys|cc v|bindgen|cmake|pkg-config"` → **零筆**。純 Rust 有 primary source 支撐。

### 1.3 上游狀態（GitHub API）

- dnglab：731★、86 個 open issue、最後 push 2026-12-08、license `LGPL-2.1`、未 archived → **活躍**。
- README 自述（primary quote，`README.md:9`、`:12-13`）：「It is currently in alpha state…」「Rawler crate is now published to crates.io, but please notice that the API is not yet stable and thus rawler is not following SemVer.」→ spec §7.1 R5 的描述正確。
- README 另有一段對本專案很關鍵的警語（`README.md:440`）：「If you need to process untrusted files in an environment that could be harmed by malformed input, or where panics/aborts are unacceptable, we recommend **not** using dnglab/rawler at all.」→ 見 §9 R5。

---

## 2. 格式：支援什麼、怎麼 probe

### 2.1 副檔名清單（`src/decoders/mod.rs:145-158`）

```rust
const SUPPORTED_FILES_EXT: [&str; 29] = [
  "ARI", "ARW", "CR2", "CR3", "CRM", "CRW", "DCR", "DCS", "DNG", "ERF", "IIQ", "KDC",
  "MEF", "MOS", "MRW", "NEF", "NRW", "ORF", "ORI", "PEF", "RAF", "RAW", "RW2", "RWL",
  "SRW", "3FR", "FFF", "X3F", "QTK",
];
pub fn supported_extensions() -> &'static [&'static str] // 全大寫
```

**這個清單不是能力保證**：它只是「rawler 認得的副檔名」，`.3FR`／`.FFF` 在 0.8.0 裡沒有專屬 decoder（Hasselblad 走 TIFF `Make = "Hasselblad"` 的 TFR decoder），`.CRW` 有 decoder 但沒有 preview。**判斷能不能預覽要看 §3 的表，不是這一行。**

### 2.2 偵測是真的讀檔頭，不是看副檔名（`RawLoader::get_decoder`，`src/decoders/mod.rs:909-1090`）

順序固定，逐項比對：

| # | 檢查 | 判準 | 對應 decoder |
|---|---|---|---|
| 1 | `mrw::is_mrw` | offset 0 起 4 bytes == `\0MRM`（`mrw.rs:29` `MRW_MAGIC = 0x004D524D`） | MRW（Minolta） |
| 2 | `raf::is_raf` | offset 0 起 8 bytes == `FUJIFILM`（`raf.rs:63-68`） | RAF（Fuji） |
| 3 | `ari::is_ari` | `ARRI`（`ari.rs:18-23`） | ARI（ARRI） |
| 4 | `qtk::is_qtk` | `qktk` 或 `qktn`（`qtk.rs:41-46`） | QTK（Apple QuickTake） |
| 5 | `ciff::is_ciff` | offset 6..14 == `HEAPCCDR`（`src/formats/ciff`:43） | CRW（Canon 舊檔） |
| 6 | `jfif::is_exif` | `FF D8 FF E1`（`formats/jfif.rs:314-322`）＋ `Make` 比對 | MRW（Konica Minolta） |
| 7 | `x3f::is_x3f` | `FOVb`（`x3f.rs:6-11`） | X3F（Sigma） |
| 8 | BMFF `ftyp` | compatible brand 含 **`crx `**（`formats/bmff/mod.rs:324-326`） | **CR3／CRM（Canon）** |
| 9 | generic TIFF | `II*\0` 或 `MM\0*`，再讀 IFD0 | 見下 |
| 10 | 檔案大小比對 | 對「naked」CHDK 機型 | NKD |
| 11 | 都不符 | `RawlerError::Unsupported { what: "No decoder found", … }` | — |

第 9 步的 TIFF 分支（`mod.rs:980-1075`）：

1. IFD0 有 `DNGVersion`（0xC612）→ **DNG**（DNG 是 self-describing，**不需要查相機資料庫**）。
2. 否則看 `Make` 字串：`Canon`→CR2、`SONY`→ARW、`Nikon`／`NIKON CORPORATION`→NEF、`NIKON`→NRW、`PENTAX`／`PENTAX Corporation`／`RICOH IMAGING COMPANY, LTD.`→PEF、`OLYMPUS*`／`OM Digital Solutions`→ORF、`Panasonic`／`LEICA*`→RW2、`SAMSUNG`→SRW、`Hasselblad`→TFR、`Phase One`／`Leaf`→IIQ、`SEIKO EPSON CORP.`→ERF、`EASTMAN KODAK`／`KODAK`／`Kodak`→KDC／DCS／DCR、`Mamiya-OP Co.,Ltd.`→MEF、`FUJIFILM` **被註解掉**（RAF 只靠 `FUJIFILM` magic）。
3. 都不符 → `Unsupported { what: "Couldn't find a decoder for make …" }`。

**相機資料庫**：857 台機身（`SUPPORTED_CAMERAS.md`，2026-12-10 的 main：Canon 195、Panasonic 140、SONY 116、FUJIFILM 88、Nikon 92、Olympus／OM 63、Samsung 21…）。**0.8.0 的 decoder 在建構子就查資料庫**，所以「不在清單的機型」連 metadata／preview 都拿不到（ARW 的 `check_supported_with_mode` 在 `arw.rs:79`）。上游 2026-10-25 已修（issue #881），**但沒有 release**。

### 2.3 給檢視器 registry 的 magic 建議

v1 的 registry「認得副檔名／magic」（§4.2 末段），RAW 這格建議：

- **TIFF 系 RAW（CR2／NEF／ARW／ORF／RW2／PEF／DNG／IIQ／3FR…）在 magic 層無法區分**——大家都是 `II*\0`／`MM\0*`，要讀 `Make`／`DNGVersion` 才知道。所以**以副檔名決定**，magic 只當 sanity check。唯一可加的便宜判斷是 CR2 的 offset 8 `CR\x02\0`（Canon 專屬）。
- **非 TIFF 系可以用 magic 分流**：CR3／CRM `ftyp` 含 `crx `（offset 4 起 `ftyp`，brand 在 offset 8）、RAF `FUJIFILM`、X3F `FOVb`、CRW `HEAPCCDR`（offset 6）、MRW `\0MRM`。
- **`.dng` vs `.tif` 衝突**：DNG 就是 TIFF。規則是「副檔名 `.dng` → RAW；`.tif`／`.tiff` → v1 的 TIFF decoder」，不要用 `DNGVersion` 去搶 `.tif`，否則會改到 v1 的 TIFF 行為（**工程判斷**）。
- 目錄清單的樂觀顯示沿用 v1 政策：**認識的副檔名就先列出、打開才回 `Unsupported`／`Unavailable`**，不要隱藏（§4.2「未提供解碼器時」的規則）。

---

## 3. Preview：實際 API、每格式覆蓋、錯誤語意

### 3.1 真正的簽名（0.8.0）

```rust
// rawler/src/decoders/mod.rs:330-368 —— trait Decoder: Send
pub trait Decoder: Send {
  fn raw_image(&self, file: &RawSource, params: &RawDecodeParams, dummy: bool) -> Result<RawImage>;

  /// 有實作者：dng（root IFD 的 NewSubFileType == 1）
  fn thumbnail_image(&self, _file: &RawSource, _params: &RawDecodeParams)
      -> Result<Option<DynamicImage>> { Ok(None) }

  /// 有實作者：mrw
  fn full_image(&self, _file: &RawSource, _params: &RawDecodeParams)
      -> Result<Option<DynamicImage>> { Ok(None) }

  /// ★ preview-only 的入口。預設實作回 Ok(None)。
  fn preview_image(&self, _file: &RawSource, _params: &RawDecodeParams)
      -> Result<Option<DynamicImage>> { Ok(None) }

  fn raw_metadata(&self, file: &RawSource, params: &RawDecodeParams) -> Result<RawMetadata>;
  fn ifd(&self, _wk_ifd: WellKnownIFD) -> Result<Option<Rc<IFD>>> { Ok(None) } // 只有 dng 有實作
  fn format_hint(&self) -> FormatHint;
}

// rawler/src/lib.rs:241 —— 唯一需要的進入點
pub fn get_decoder(rawfile: &RawSource) -> Result<Box<dyn Decoder>>;
// rawler/src/rawsource.rs:29 —— mmap（memmap2）＋ MAP_POPULATE，注意回傳的是 io::Result
pub struct RawSource;
impl RawSource { pub fn new(path: &Path) -> std::io::Result<Self>; }
//   → 開檔失敗要映射成 ViewerError::Io，不是 Corrupt

pub struct RawDecodeParams { pub image_index: usize } // 只有 CR3 用到
```

- **`RawImage` 沒有任何 preview／thumbnail 欄位**（`src/rawimage.rs:202-254`：`camera`／`make`／`model`／`width`／`height`／`cpp`／`bps`／`wb_coeffs`／`whitelevel`／`blacklevel`／`xyz_to_cam`／`photometric`／`active_area`／`crop_area`／`blackareas`／`orientation`／`data`／`color_matrix`／`dng_tags`／`fuji_rotation_width`）。preview 一定走 `Decoder`。
- **正確用法**（preview-only，不碰像素陣列）：

```rust
let f = rawler::rawsource::RawSource::new(path)?;
let dec = rawler::get_decoder(&f)?;                     // 只解析容器 + 查相機
let meta = dec.raw_metadata(&f, &params)?;              // orientation 在這裡
match dec.preview_image(&f, &params)? {                 // ★ 只讀內嵌 JPEG／strip
    Some(img) => { /* img.to_rgba8() */ }
    None => return Err(Unsupported),                    // 不要 fallback！
}
```

### 3.2 每個 decoder 的 preview 實作（0.8.0，逐檔核對）

| 格式家族 | `preview_image` | 資料來源 | 典型尺寸 | 失敗時 |
|---|---|---|---|---|
| **ARW**（Sony） | ✅ `arw.rs:227` | root IFD `JPEGInterchangeFormat`／`…Length` | 1616×1080 級或 full-size | JPEG 壞 → `Err(DecoderFailed)` |
| **CR2**（Canon） | ✅ `cr2.rs:304` | IFD0 的 single strip（Compression 6＝old-JPEG；1＝未壓縮 RGB8） | **full-size**（例 5472×3648） | `Err` |
| **CR3／CRM**（Canon） | ✅ `cr3.rs:420` | BMFF `trak` 的 **`PreviewBig`** sample（`Cr3ImageType::PreviewBig = 2`） | 1620×1080～full-size | 非 JPEG（HDR PQ／HEIF）→ **`Ok(None)`**；`RAWLER_IGNORE_PREVIEWS=1` → `Err` |
| **DNG** | ✅ `dng.rs:103` | `SubIFDs` 中 `NewSubFileType == 1` 的那個 IFD（JPEG、8/16-bit、或 float） | 視檔案 | `Err`（含 `unimplemented!()`，見 §9） |
| **NEF**（Nikon） | ✅ `nef.rs:337` | 掃所有 `NewSubFileType == 1` 且帶 `JPEGInterchangeFormatLength` 的 IFD，**挑最大那張**；沒有就用 root IFD | 160×120～full-size | `Err` |
| **PEF**（Pentax） | ✅ `pef.rs:137` | makernote `PreviewImageStart/Length`；**再用 `PreviewImageBorders` 裁掉黑邊** | 視機型 | `Err` |
| **RAF**（Fuji） | ✅ `raf.rs:467` | RAF 內嵌 JPEG（`read_embedded_jpeg`） | 視機型 | `Err` |
| **RW2／RWL**（Panasonic／Leica） | ✅ `rw2.rs:198` | `PanasonicTag::JpegData`（0x002e） | 視機型 | `Err` |
| **TFR**（Hasselblad） | ✅ `tfr.rs:90` | root IFD strip（同 CR2 模式） | 視機型 | `Err` |
| **ORF／ORI**（Olympus／OM） | ❌ 回 `Ok(None)` | 檔案**有** 3200×2400 級預覽 JPEG（issue #880 實測 OM-5），但 0.8.0 沒讀 | — | 靜默 `None` |
| **SRW**（Samsung） | ❌ `Ok(None)`（0.8.0） | 上游 2026-12-08 才補（#1009），未 release | — | 靜默 `None` |
| **NRW**（Nikon Coolpix）、CRW、MRW、IIQ、KDC／DCR／DCS、ERF、MEF、MOS、X3F、ARI、QTK、NKD | ❌ 回 `Ok(None)` | 多數檔案其實有內嵌 JPEG，crate 沒實作 | — | 靜默 `None` |
| **3FR／FFF**（Hasselblad） | ⚠️ 無專屬 decoder；TIFF 的 `Make = "Hasselblad"` → **TFR**（有 preview） | 同 TFR | 視機型 | `Err`；**未實測** |

> 這張表是 0.8.0 的事實。**上游 main 在 2026-10-25 補了 ORF 的 `preview_image`＋`thumbnail_image`（`main:orf.rs:359,372`）與「未知機型也能取 metadata／preview」（#881），2026-12-08 補了 SRW（#1009）**；但 `main` 的 `rawler/Cargo.toml` 版本仍是 `0.8.0`，crates.io 沒有更新的版本 → **v1.1 不能假設這些有**。

### 3.3 「沒有 preview」到底回什麼？

- **`preview_image()` 回 `Ok(None)`**。不是 `Unsupported`、不是 error。
- crate 內建的 helper 會在 `None` 時**往下掉**（`analyze.rs:204-240`）：

```rust
pub fn extract_preview_pixels(...) -> Result<DynamicImage> {   // :219
  match decoder.preview_image(...)? { Some(p) => Ok(p), None => extract_full_pixels(...) }  // :224
}
pub fn extract_full_pixels(...) -> Result<DynamicImage> {      // :204
  match decoder.full_image(...)? { Some(p) => Ok(p), None => raw_to_srgb(...) }             // :209
}
pub fn extract_thumbnail_pixels(...) -> Result<DynamicImage> { // :234
  match decoder.thumbnail_image(...)? { Some(t) => Ok(t), None => extract_preview_pixels(...) } // :239
}
```

→ **對 ORF 呼叫 `extract_preview_pixels` 會得到一次完整 RAW decode＋demosaic**（24 MP 是秒級、數百 MB），而呼叫端看到的是「成功」。這是本票最重要的一個陷阱。**檢視器只准用 trait 的 `preview_image()`。**

- 只有兩種錯誤型別（`src/lib.rs:121-127`）：

```rust
pub enum RawlerError {
  Unsupported { what: String, model: String, make: String, mode: String },
  DecoderFailed(String),
}
```

`Unsupported` 有三種來源，**語意不同但型別相同**：(a) 認不出容器（`what: "No decoder found"`）；(b) 認得容器但 `Make` 不在分派表；(c) 相機不在資料庫（`what: "Unknown camera"`）。→ 我們的 adapter 須看 `what`／`make`／`model` 三個欄位分類，不能只看 variant。

### 3.4 三個必須自己補的洞

1. **panic 隔離**：`RawLoader::decode()` 有 `catch_unwind`（`mod.rs:1096`），但 **`preview_image()`／`raw_metadata()` 沒有**。已知會 panic 的點在 DNG 的 TIFF→`DynamicImage` 轉換：`dynamic_image_from_ifd` 對 `cpp` 不是 1／3、或 `BitsPerSample` 是 24／32（整數）走 `unimplemented!()`（`mod.rs:536,554,557,565`）。→ **adapter 內每個 rawler 呼叫都包 `catch_unwind`**（panic 轉 `Corrupt`／`Internal`），這正好符合 §4 的「T1 解碼一律在 catch_unwind 的 worker 內」。
2. **環境變數**：`RAWLER_IGNORE_PREVIEWS=1` 會讓 CR3 的 preview 直接回 `Err`（`envparams.rs:6-14`、`cr3.rs:421-423`）。不要設它，也不要讓使用者的環境影響行為（可在 log 記一次）。
3. **`image_index`**：`RawDecodeParams::default()` 是 `image_index: 0`。除 CR3 外，`image_index != 0` 一律回 `None`。RAW 的 `frame_count` 建議固定 **1**，不要曝露這個參數。

---

## 4. 像素：Orientation／ICC／16-bit→8-bit

### 4.1 Orientation

- **`preview_image()` 回來的 `DynamicImage` 是檔案裡存的樣子，rawler 不旋轉、不翻轉。** 九個實作裡沒有任何 orientation 相關程式碼：JPEG 路線就是「取 subview → `image::load_from_memory_with_format(..., Jpeg)`」，DNG 路線是 strip → `DynamicImage`，PEF 只裁黑邊。
- **不要用 `RawImage.orientation`**：它是 `Orientation::Normal` 寫死的，原始碼就留著 `//cam.orientation, // TODO fixme`（`rawimage.rs:399`）。只有 DNG 明確覆寫（`dng.rs:41,72`）與 QTK 依檔頭覆寫（`qtk.rs:88-113`）。
- **要用 EXIF 的 0x0112**：`raw_metadata().exif.orientation: Option<u16>`（`exif.rs:15-16`，由 `Exif::new(root_ifd)` 讀 root／EXIF IFD）。→ adapter 把 1–8 映射成 spec §3.2 的 `Orientation`，`Frame` 照 v1 規則「像素永遠 source 方向、轉正由 render 做座標映射」，**不做像素旋轉**。
- **未實測**：內嵌預覽本身是否已被相機轉正。多數機型不會（旋轉只在 metadata），但 Canon／Sony 的某些 preview sample 可能已經是轉正的。→ 需要 fixtures 驗（§10）。**工程判斷**：先用 EXIF orientation、並在驗收票放一張 `Orientation=6` 的 RAW。
- **尺寸語意**：PEF 會用 `PreviewImageBorders` 裁掉預覽黑邊（`pef.rs:169-190`），所以「預覽尺寸 ≠ 檔內儲存尺寸 ≠ 感光元件尺寸」。`SourceMeta.size` 只能用 `DynamicImage` 的寬高（＝真的會畫出來的像素）。**若要顯示感光元件尺寸**，另一條路是 `raw_image(path, params, /*dummy=*/true)`：它不讀像素（`alloc_image_plain_typed` 在 dummy 時用 `Vec::with_capacity`，只留虛擬記憶體，`pixarray.rs:76-83,623-633`），代價是多一次完整 IFD／makernote 解析。**建議 v1.1 不做**，狀態列顯示預覽尺寸並標「預覽」（見 §8.5）。

### 4.2 ICC

- **拿不到。** `IccProfile = 0x8773` 只出現在 tag 列舉（`tags.rs:370`）與 TIFF 的 sub-IFD tag 清單（`formats/tiff/reader.rs:31`），沒有任何 API 把 bytes 取出來；`RawMetadata`（`mod.rs:238-245`）只有 `exif`／`model`／`make`／`lens`／`unique_image_id`／`rating`。預覽 JPEG 的 APP2 ICC segment 在 `image` 的 JPEG decoder 就被丟掉了。
- **這不影響 v1 政策**：v1 只假設 sRGB、ICC 只保存 bytes 不轉換（§4.7）。內嵌預覽是**相機自己算好的 sRGB 成品**（不是 linear），所以 `icc_profile: None` 是正確答案，不是妥協。→ spec 寫「RAW 預覽：`icc_profile = None`；不做色彩管理」即可。

### 4.3 16-bit → 8-bit

- **JPEG 預覽本來就是 8-bit**（ARW／CR2 壓縮／CR3／NEF／PEF／RAF／RW2）；只有 **DNG 的 preview IFD 可能是 16-bit 或 float**（`bits 9..=16` → `ImageRgb16`／`ImageLuma16`；`SampleFormat` float → `ImageRgb32F`，`mod.rs:517-568`）。
- **轉換方式**：`DynamicImage::to_rgba8()` 對 u16 用 `(c16 + 128) / 257`（`image 0.25.10 src/color.rs:549`），對 f32 用 `normalize_float` clamp 到 0..1（`color.rs:524-528`）。→ 8-bit sRGB 預覽／16-bit sRGB 預覽都能正確落到 8-bit，**不需要自己做 gamma**。
- **float 預覽是可疑資料**：rawler 自己在 `mod.rs:561` 留註解「This may not work, rescaling required.」。→ 若 `color()` 是 `Rgb32F`，**工程判斷**：先試 `to_rgba8()`，結果若全黑／全白再回 `Corrupt`（不要信任 clamp）。
- **`cpp` 不合法直接 panic**：`dynamic_image_from_ifd` 對 `cpp` 不是 1／3 走 `unimplemented!()`（`mod.rs:536,554,557,565`）→ 這是 §3.4 的 catch_unwind 理由。
- **記憶體**：24 MP 的 RGB8 是 72 MB，`to_rgba8` 再配置 96 MB。建議直接 `image::codecs::jpeg::JpegDecoder::new(buf)` ＋ `read_image` 到目標 RGBA8 buffer（**工程判斷**，可省一次 72 MB），或至少在 preview 落地後立刻丟掉 `DynamicImage`。

---

## 5. 依賴政策：LGPL-2.1、feature gate、build／size／memory

### 5.1 授權

- crates.io license 欄位 `LGPL-2.1`；`.crate` 內的 `LICENSE` 就是 **GNU Lesser General Public License Version 2.1, February 1999** 全文。
- 這是本專案**預設 build 裡第一個 LGPL 元件**（v1 的 §4.6 寫「v1 的授權是 MIT／Apache／BSD／CC0／OFL；LGPL 只在 v1.1／v2 出現」——`raw` default on 之後這句必須改成 v1.1 的版本）。
- Rust 預設 static link。**個人使用、不散布**時沒有 §6 的 relink 義務（沿用 #3 §2 的判定）；一旦散布就要提供可重新連結的 object files。→ spec 保留「不散布」前提，並在 §4.6 的授權表加上 `rawler`／LGPL-2.1 這一列。
- **`rawler` 是 LGPL-2.1、不是 LGPL-3**；`libopenraw` 才是 LGPL-3.0-or-later（§7）。這一格不影響選擇（兩者都不散布可用），但別把授權寫錯。

### 5.2 feature gate 的形狀（重要：切不乾淨）

- `rawler` 沒有「只要 preview」的 feature；features 只有 `clap`／`inspector`／`rawdb`。**開 `raw` feature 就是整個 crate 進來**（含 demosaic、X-Trans、CRX、DNG JXL）。能做的只有「執行期不要呼叫 develop」，編譯期沒有東西可切。
- 建議的 Cargo 寫法：

```toml
[features]
default = ["raw"]
raw = ["dep:rawler"]

[dependencies]
rawler = { version = "=0.8.0", optional = true, default-features = false }
```

`rawler` 沒有 default features，這行等於「不開 `rawdb`／`clap`／`inspector`」。**精確鎖 `=0.8.0`**（R5：不遵循 SemVer）。

### 5.3 build 成本（實測，2026-12-10，本機 WSL2）

| 項目 | 數字 |
|---|---|
| 冷 release build（只有 `rawler` 一個依賴的 probe，`opt-level = 3`、`strip = "symbols"`） | **78.3 s wall**（user 681 s＋sys 38 s，約 9 核並行） |
| 編譯期 peak RSS | **1.02 GiB** |
| 編進去的 crate 數 | 103 |

> 這是「`cargo build` 從零到能跑 preview」的實測，不含本專案其他依賴。**工程判斷**：對「預設 build 純 Rust」的政策不構成問題（沒有 C toolchain、沒有網路、沒有系統套件），但 78 s 是本專案目前最貴的單一 T1 依賴，值得在 §4.6 註明。

### 5.4 二進位大小（實測，strip 後）

| binary | 內容 | 大小 |
|---|---|---|
| `hello` | 什麼都沒有 | 337 KB |
| `jpegprobe` | `image`（只有 `jpeg` feature）＋ timing 程式 | 721 KB |
| `rawprobe` | 上面再加 `rawler`（走 `get_decoder`＋`preview_image`＋（fallback 路徑讓 develop 也被 link）） | **7.45 MB** |

→ **`raw` feature 的邊際成本 ≈ +6.7 MB**。這 6.7 MB 含整包 parser、demosaic、`jxl-oxide`（DNG 的 JXL 壓縮，**不能關**，它是非 optional 依賴）、`rayon`、`chrono`／`serde`／`toml`／`uuid`。**工程判斷**：以桌面應用來說可接受；比 `libheif`／GStreamer 便宜得多。

### 5.5 記憶體

- `RawSource` 是 **mmap**（`memmap2`），而且用了 **`MmapOptions::populate()`＋`Advice::WillNeed`＋`Advice::Sequential`**（`rawsource.rs:29-35`）＝對映時就把整檔 prefault 進來。60 MB 的檔案實測 **`RawSource::new` 3.4–8.0 ms**（page cache 熱）；冷啟動就是一次 60 MB 的磁碟讀。→ 「開檔」不是 0 成本，但可以接受。
- 預覽解碼本身的峰值（實測 `/proc/self/status` 的 `VmHWM`）：**20 MP 預覽 169 MiB、24 MP 預覽 192 MiB**（JPEG 解碼＋`to_rgba8` 的中間緩衝）。
- 對照 §4.5 的 **1.5 GB decoded** 預算：一次 24 MP 預覽約吃掉 1/8，安全；但 **decode lane 一次只能有一個 RAW 預覽在跑**，不要把它跟 v1 的 fit／tile 並行。

---

## 6. 效能：24 MP 預覽 ≤500 ms 可行嗎？

### 6.1 機制

preview-only 的成本＝`RawSource::new`（mmap＋**整檔 prefault**，實測 60 MB 檔 3.4–8.0 ms 熱快取）＋容器解析（IFD／BMFF，未實測，**工程判斷** ≤10 ms）＋**一次 JPEG 解碼**（或 16-bit DNG strip 解壓）＋`to_rgba8`。**沒有 demosaic、沒有白平衡、沒有色彩矩陣。**

### 6.2 實測（本機 WSL2／無 GPU；JPEG 是純 CPU，GPU 不影響）

固定 fixture，每次 `image::load_from_memory_with_format(Jpeg)` ＋ `to_rgba8()`，跑三輪：

| 影像 | 像素 | JPEG 解碼 | `to_rgba8` | 合計 |
|---|---|---|---|---|
| 1620×1080 真實照片（典型小預覽） | 1.75 MP | 9.8 / 10.7 / 15.2 ms | 3.8 / 5.3 / 6.2 ms | **14–21 ms** |
| 3840×1725 真實照片 | 6.6 MP | 35.6 / 32.4 / 38.9 ms | 14.1 / 13.9 / 14.6 ms | **46–54 ms** |
| 6000×3370 真實照片（**20 MP full-size 預覽**） | 20 MP | 121 / 112 / 132 ms | 58 / 46 / 49 ms | **158–181 ms** |
| 6000×4000 合成圖（專案既有 fixture） | 24 MP | 60 / 59 / 90 ms | 59 / 53 / 58 ms | **112–148 ms** |

> fixture 來源：`photo-real-3840.jpg` 是 Wikimedia Commons 的真實照片（1.6 MB），另用 `image` 的 JPEG encoder 重採樣成 1620×1080 與 6000×3370；`photo-24mp.jpg` 是專案 `.worktrees/_scratch/fixtures/` 既有的合成圖（熵低，所以解碼偏快，是**下界**）。

### 6.3 結論

- **24 MP full-size 內嵌預覽：約 110–190 ms，含容器解析也在 200 ms 內 → ≤500 ms 有 2.5–4 倍餘裕。**
- **縮圖成本**：從預覽（不是 RAW）縮到 160×120／320×240＝幾 ms；若直接解 1620×1080 預覽再縮，仍是 **<25 ms** 等級，遠優於 §4.5 的「未命中 ≤300 ms」。
- **風險格**：**100 MP 級機身**（GFX100／GFX100 II、X2D 65 MP、a7R V 61 MP）若也存 full-size preview，解碼量是 24 MP 的 2.5–4 倍 → **300–800 ms，可能超標**。→ spec 的「RAW 預覽 ≤500 ms」要寫清楚量測機型或像素上限（§8.4 建議 ≤24 MP 為 gate、>24 MP 為 target）。
- **地雷**：preview 不存在時若走 fallback develop，24 MP 是**秒級**（§4.5 給 v2 的預算是 ≤10 s）→ 比預覽慢 20–60 倍，且會在 UI 上看起來「卡住」。這是「絕不 fallback」的效能理由。

---

## 7. 替代品

| 方案 | 版本／維護 | 授權 | 有 preview API？ | 判斷 |
|---|---|---|---|---|
| **`rawler` 0.8.0** | 2026-08-30，731★，86 open issue，活躍 | LGPL-2.1 | ✅ `Decoder::preview_image`＋`thumbnail_image`，九個格式家族 | ✅ **v1.1 首選**（唯一同時有 preview 與 metadata、純 Rust、可直接用） |
| `zenraw` 0.3.0 | 2026-12-09 發布、3 個 release 都在 2026、**4★**、MSRV 1.93；backend 是 `rawloader`／`rawler`／`darktable-cli` | **AGPL-3.0-only** 或 Imazen 商業授權 | ❌ README 全文沒有 preview／thumbnail；輸出只有 develop 後的 u16／f32 | ❌ **授權直接出局**（#3 已定「AGPL 不進預設值」）；而且它做的事正是我們 v1.1 不做的 demosaic |
| `rawloader` 0.37.2 | 2026-08-15（隔 4 年才有新 release），387★ | LGPL-2.1 | ❌ `RawImage` 無 preview、無 demosaic | ❌ 只能拿 raw pixels，preview-only 用不到 |
| `libopenraw` 0.4.0-alpha.13 | 2026-09-18，**alpha 從 2023 至今**（alpha.8→13），GNOME glycin 在用 | **LGPL-3.0-or-later** | ⚠️ 有 `Thumbnail`／`ThumbDesc` 型別與 per-format `thumbnails()`，但**公開 API 尚未把「拿最大預覽」曝露出來**（`fn thumbnails()` 是 private trait method，`container.rs:118`） | ⚠️ 觀察，不是 v1.1 選項 |
| LibRaw（FFI） | 0.22.3（#3 查證） | LGPL-2.1 或 CDDL-1.0 | ✅（`libraw_unpack_thumb`） | ❌ C++ FFI、`libraw-rs` 停在 2021；破壞「預設 build 純 Rust」 |
| rawspeed（FFI） | v3.6（#3 查證） | LGPL-2.1 | ❌ 只負責載入 raw | ❌ C++／clang、無穩定 API |
| `dnglab` CLI（子行程） | 0.8.0 | LGPL-2.1 | ⚠️ 有 `process-raw`（develop，不是 preview） | ❌ 為了一張預覽 spawn 一個 demosaic CLI，比 fallback 更慢；且發行版沒有這個套件 |

**結論**：`zenraw` 的出現不改變選擇——它授權更差（AGPL）、沒有 preview、且是 develop 導向。`rawler` 仍是唯一能滿足「只讀檔內 preview」的純 Rust 選項。**真正需要盯的是 `rawler` 的下一版**（ORF／SRW／未知機型，§3.2）。

---

## 8. 建議：給 D1 的可貼規格參數

### 8.1 v1.1 支援的 RAW 格式（§4.2 那一列拆成「有預覽／沒有」）

**v1.1 支援（預覽可用）**：`CR2`、`CR3`／`CRM`、`NEF`、`ARW`、`DNG`、`RAF`、`RW2`／`RWL`、`PEF`、`TFR`（Hasselblad；`3FR`／`FFF` 走同一條，未實測）。

**v1.1 認得但回 `Unsupported`（附原因）**：`ORF`／`ORI`（Olympus／OM System）、`NRW`（Nikon Coolpix）、`SRW`、`CRW`、`MRW`、`IIQ`、`KDC`／`DCR`／`DCS`、`ERF`、`MEF`、`MOS`、`X3F`、`ARI`、`QTK`。

- 理由要寫進 §4.7：「`rawler` 0.8.0 只實作九個格式家族的內嵌預覽；其餘格式的檔案多半**有**預覽 JPEG，但 crate 沒有讀取路徑。上游已補 ORF／SRW，等新 release 再開。」
- **ORF 是最大缺口**（Olympus／OM System 在相機資料庫裡共 69 台）。**工程判斷**：若 D1 認為 ORF 必須在 v1.1 就有，唯一乾淨的做法是等 `rawler` 新 release；自己補一個「TIFF IFD0/SubIFD 抓 JPEGInterchangeFormat」的小 parser 會變成第二個 RAW parser，違反 #3 的「不要引第二個 decoder」原則。

### 8.2 錯誤分類（把 rawler 的兩種 error 映到 §3.2 的 `ViewerError`）

| 情境 | rawler 訊號 | 建議的 `ViewerError` | 使用者看到 |
|---|---|---|---|
| feature `raw` 沒編進來 | — | `Unavailable { component: "raw", hint: … }` | 「此版本未包含 RAW 支援」 |
| 容器認不出（`what: "No decoder found"`） | `Unsupported` | `Unsupported { format: Format::Raw, detail }` | 「不是支援的 RAW 格式」 |
| 認得容器、`Make` 不在分派表 | `Unsupported { what: "Couldn't find a decoder for make …" }` | `Unsupported { detail: "rawler 不支援 <make>" }` | 同上，detail 帶 make |
| 相機不在資料庫（`what: "Unknown camera"`） | `Unsupported` | `Unsupported { detail: "rawler 0.8.0 不認得此機型" }` | 同上，detail 帶 model |
| **格式有預覽、這台沒有**（`preview_image` → `Ok(None)`） | `None` | `Unsupported { detail: "此 RAW 沒有可用的內嵌預覽" }` | 「此檔案沒有內嵌預覽」 |
| 預覽 JPEG／strip 壞掉 | `Err(DecoderFailed)` | `Corrupt { detail }` | §3.9 F2 的 banner |
| 預覽解碼 panic（`unimplemented!()` 等） | panic | `Corrupt`（catch_unwind 後） | 同上＋log |
| 像素超過預算（>375 MP 政策） | — | `ResourceLimit { limit: "375 MP", actual }` | §3.9 F1 |

- **`preview_image` 回傳的 `Err` 一律當 `Corrupt`**：0.8.0 的 `DecoderFailed` 幾乎都來自 JPEG 解碼失敗或 I/O，把它當「檔案壞了」是誠實的分類。
- **不要**把「沒有預覽」做成 `Unavailable`——`Unavailable` 在 v1 的語意是「缺元件／版本不提供」，這裡缺的是檔案內的資料。

### 8.3 Decoder 介面（形狀照 v1，不改契約）

```rust
// src/decode/raw.rs（feature = "raw"）
struct RawSourceDecoder { meta: SourceMeta, path: PathBuf }

// probe（在 Decode lane，不在 UI thread）
//   get_decoder + raw_metadata → Orientation、make/model（給 log／狀態列）
//   preview_image             → 尺寸 + 像素
//   → SourceMeta {
//        format: Format::Raw,
//        frame_count: 1,
//        delays: vec![],
//        orientation: <EXIF 1–8 映射>,
//        icc_profile: None,
//        capabilities: Capabilities {
//            scalable_render: false, animation: false, multi_page: false, editable: false },
//        size: <preview 的寬高>,
//      }

// frame(index, req)
//   index 只接受 0（>0 → Unsupported／Internal）
//   req.quality 忽略：Fast == Full（§4.7 已允許「其他格式的 Fast 可能等於 Full」）
//   回 Frame { width, height, rgba8, orientation, icc_profile: None, delay: None }
```

- **`SourceMeta` 必須在 probe 階段就拿得到 size**——RAW 的 size 只有解了預覽才知道，所以 **probe 與第一張 frame 是同一次解碼**（把 `DynamicImage` 留在 lane 內直接轉 `Frame`，不要解兩次）。這一點要寫進 spec，否則實作會變成「probe 解一次、frame 再解一次」。
- **`frame()` 的 `DecodeQuality::Full` 仍然回預覽**，不是回 demosaic。v1.1 明確「不 develop」。

### 8.4 效能與驗收（§4.5、§8）

- 目標維持「**RAW 預覽 ≤500 ms**」，但補上量測條件：**≤24 MP 的機身檔案、SSD、冷啟動、單一預覽**。>24 MP（61／65／100 MP）列 **target**，不是 gate。
- 量測腳本要量 **preview-only 路徑**（`get_decoder`＋`preview_image`＋`to_rgba8`），並印出「是否有內嵌預覽」與預覽尺寸——否則沒辦法區分「解了預覽」與「fallback 去 develop」。
- **縮圖**：走同一條 preview 路徑（≤25 ms），不需要另開路徑；`ThumbKey` 不變（§3.2 已含 path／px／mtime／size／schema）。

### 8.5 要一起改的 spec 條文

| 條文 | 現在 | 建議 |
|---|---|---|
| §4.6 授權段 | 「LGPL…只在 v1.1／v2 出現」 | 改成點名 `rawler` LGPL-2.1 進**預設** build（T1 `raw`），並記 build 78 s／+6.7 MB |
| §4.2 RAW 預覽列 | 「只讀檔內 preview，不 demosaic」 | 補「限九個格式家族；其餘回 `Unsupported`；**不得 fallback 到 develop**」 |
| §4.7 | 沒有 RAW 條目 | 新增：預覽格式清單、ORF／SRW 缺口、預覽尺寸≠感光元件尺寸、ICC=None、`Fast`＝`Full` |
| §3.2 `SourceMeta` | — | 註明 RAW 的 `size` 是**預覽**尺寸（不是感光元件），狀態列加「預覽」標記 |
| 狀態列／標題 | 顯示尺寸 | RAW 顯示「<預覽尺寸>（預覽）」，避免使用者以為檔案只有 1620×1080 |
| §7.1 R5 | 「API 未穩定」 | 補：**0.8.0 缺 ORF／SRW／未知機型**，上游已修未釋出；pin `=0.8.0`；升級要重跑 fixtures |

### 8.6 fixtures（給 #12／D4 的輸入）

- **現況**：`rawler` 的 `.crate` **不含任何 RAW 檔**（`data/testdata/samples` 只有 `.analyze.yaml`／digest 文字）；dnglab 的 git repo 也沒有（GitHub tree 11473 個路徑裡 0 個 `.dng`／`.cr2`／…）；`raw.pixls.us` 從本機是 403。**本專案目前沒有任何 RAW fixture。**
- 需要的最小集合（每個格式家族一張，再加錯誤案例）：`CR2`、`CR3`（Canon，含一張 HDR PQ 當「非 JPEG 預覽」案例）、`NEF`、`ARW`、`DNG`（一般＋16-bit＋float 各一）、`RAF`、`RW2`、`PEF`、`ORF`（**用來驗證「回 Unsupported 而不是 develop」**）、一張 `Orientation=6` 的檔案、一張截斷檔。
- 授權與大小要在 #12 決定（RAW 動輒 20–60 MB，不宜進版控；建議 fixtures 由腳本下載或產出，並在 spec 記錄來源授權）。

---

## 9. 風險（延續 #3 的編號，新增的從 R21 起）

| 代碼 | 風險 | 影響 | 緩解 |
|---|---|---|---|
| **R5**（既有，強化） | `rawler` API 未穩定、不遵循 SemVer；README 自述 alpha，且明說「panic／abort 不可接受的環境不要用 rawler」 | 升級可能 breaking；惡意檔案可能 panic／abort | pin `=0.8.0`；adapter 包一層自己的型別；**每次呼叫都 catch_unwind**；只用 preview 路徑（比 develop 的攻擊面小很多） |
| **R21** | **0.8.0 沒有 ORF／SRW 的預覽，且未知機型直接 `Unsupported`** | 大量 Olympus／OM 使用者打不開；新機型（比資料庫新）也打不開 | spec 明列；等 rawler 新 release；狀態列／錯誤訊息寫清楚原因 |
| **R22** | **`analyze::extract_preview_pixels` 的靜默 develop fallback** | 誤用時 24 MP 變秒級、數百 MB，且看起來像「預覽很慢」 | 契約層禁用該 helper；code review 檢查點；bench 印出「是否 fallback」 |
| **R23** | DNG 的 `dynamic_image_from_ifd` 對 `cpp`／`bits` 走 `unimplemented!()`（panic） | 特定 DNG 直接 panic 拖垮 worker | catch_unwind → `Corrupt`；fixtures 至少一張非 1／3 channel 的 DNG |
| **R24** | preview 尺寸 ≠ 感光元件尺寸（PEF 裁黑邊、小預覽） | 狀態列／「Actual Size」語意混淆 | spec 明訂 size 是預覽尺寸＋UI 標記 |
| **R25** | 100 MP 級 full-size preview 超過 500 ms | 大圖機身首屏慢 | 目標分級（≤24 MP gate、>24 MP target） |
| **R26** | 內嵌預覽是否已旋轉未實測 | 影像轉錯 90° | fixture `Orientation=6`；先照 EXIF 套用 |
| **R27** | LGPL-2.1 進預設 build | 未來散布要處理 static link 的 relink 義務 | 已在 §4.6 標記；沿用「不散布」前提 |

---

## 10. 未驗證／待補（誠實清單）

1. **沒有在真正的 RAW 檔上跑過**（本機與 repo 都沒有 fixture，`raw.pixls.us` 403、dnglab repo 與 `.crate` 都不含 RAW）。§3／§4 的機制是讀 0.8.0 原始碼得到的，不是實測；§6 的效能是**同一個 JPEG 解碼路徑**（`image`＋`zune-jpeg`）在一般 JPEG 上的實測，不是 RAW 檔實測。
2. **容器解析（IFD／BMFF）的成本沒有量**。60 MB RAW 的 IFD 解析估 ≤10 ms 是**工程判斷**。
3. **內嵌預覽是否已被相機旋轉**（§4.1）未驗證。
4. **ORF／SRW／未知機型的上游修正**只確認「main 有、crates.io 沒有」；沒有確認下一個 release 的時間，也沒有跑過 main 的行為。
5. **`preview_image` 的覆蓋率沒有實測**：表上「有實作」不等於「每台機型都拿得到」——例如 ARW 只認 `JPEGInterchangeFormat`，某些 Sony 機型可能把預覽放在別處；NEF 只挑最大的 `NewSubFileType == 1`。成功率要 fixtures 才能算。
6. **DNG 16-bit／float 預覽的顏色正確性**未驗證（rawler 自己對 float 有 "may not work" 的註解）。
7. **全域 rayon pool 的互動**：`rawler` 的 demosaic／`scale_u16` 用**全域** rayon pool（`dynamic_image_from_ifd` 對非 16-bit 的 strip 就走 `into_par_iter()`，`mod.rs:540-544`），與本專案 render lane 的 `fast_image_resize` 共用同一個 pool。JPEG 預覽碰不到，但 **DNG 的 16-bit／縮放 strip 預覽會**。**未實測**，是讀原始碼得知。
8. **build 78 s 是冷快取、單一 crate 依賴的 probe**；加進本專案（已有 `image`／`rayon`／`serde`／`thiserror`）後邊際成本會低於這個數字，但沒有實測。

---

## 11. 來源

**crates.io／registry API（2026-12-10）**
- rawler：<https://crates.io/api/v1/crates/rawler>（0.8.0／2026-08-30／LGPL-2.1／rust-version 1.89／293,791 downloads）
- rawloader：<https://crates.io/api/v1/crates/rawloader>（0.37.2／2026-08-15）
- zenraw：<https://crates.io/api/v1/crates/zenraw>（0.3.0／2026-12-09／AGPL-3.0-only OR LicenseRef-Imazen-Commercial／rust-version 1.93）
- libopenraw：<https://crates.io/api/v1/crates/libopenraw>（0.4.0-alpha.13／2026-09-18／LGPL-3.0-or-later）
- crate 原始碼（下載 `.crate` 解開）：`https://static.crates.io/crates/rawler/rawler-0.8.0.crate`、`https://static.crates.io/crates/libopenraw/libopenraw-0.4.0-alpha.13.crate`

**`rawler` 0.8.0 原始碼（行號以解開的 `.crate` 為準）**
- `Decoder` trait（`preview_image`／`thumbnail_image`／`full_image`／`ifd`）：`src/decoders/mod.rs:330-368`
- preview 實作：`arw.rs:227`、`cr2.rs:304`、`cr3.rs:420`、`dng.rs:95,103`、`nef.rs:337`、`pef.rs:137`、`raf.rs:467`、`rw2.rs:198`、`tfr.rs:90`
- 偵測鏈：`src/decoders/mod.rs:909-1090`；magic：`mrw.rs:29`、`raf.rs:63`、`ari.rs:18`、`qtk.rs:41`、`x3f.rs:6`、`src/formats/ciff:43`、`formats/jfif.rs:314`、`formats/bmff/mod.rs:324`
- 副檔名：`src/decoders/mod.rs:145-158`
- helper 的 fallback：`src/analyze.rs:204-240`
- 錯誤型別：`src/lib.rs:121-127`；`catch_unwind`：`src/decoders/mod.rs:1096`
- `RawImage` 欄位（無 preview）：`src/rawimage.rs:202-254`；`orientation` 寫死 `Normal`：`src/rawimage.rs:399`（`new_with_data` 在 `:489`）
- `dynamic_image_from_ifd`／`unimplemented!()`／float 預覽：`src/decoders/mod.rs:510-568`
- dummy 配置：`src/pixarray.rs:76-83,623-633`；`RawImage::new` 的 dummy assert：`src/rawimage.rs:332`
- 環境變數 `RAWLER_IGNORE_PREVIEWS`：`src/envparams.rs:6-14`
- `Exif.orientation`：`src/exif.rs:15-16`；ICC tag 只在列舉：`src/tags.rs:370`

**上游 repo（2026-12-10）**
- dnglab README（alpha／不遵循 SemVer／untrusted 檔案警語）：<https://github.com/dnglab/dnglab/blob/main/README.md>
- 支援機型清單（857 台）：<https://github.com/dnglab/dnglab/blob/main/SUPPORTED_CAMERAS.md>
- release v0.8.0（2026-08-30）：<https://github.com/dnglab/dnglab/releases/tag/v0.8.0>
- ORF 預覽：<https://github.com/dnglab/dnglab/issues/880>（2026-10-25 closed；main 的 `rawler/src/decoders/orf.rs:359,372`）
- 未知機型的 metadata／preview：<https://github.com/dnglab/dnglab/issues/881>（2026-10-25 closed）
- SRW 預覽：<https://github.com/dnglab/dnglab/issues/1009>（2026-12-08 closed）
- main 的 `rawler/Cargo.toml`（`default = ["crx"]`、`jxl-oxide 0.12.3`、`moxcms`、`libloading`；版本仍 0.8.0）：<https://github.com/dnglab/dnglab/blob/main/rawler/Cargo.toml>

**其他格式／函式庫**
- `zenraw` README（backends／無 preview／AGPL 雙授權）：<https://github.com/imazen/zenraw/blob/main/README.md>
- `libopenraw`（`Thumbnail`／`ThumbDesc`／private `thumbnails()`）：`libopenraw-0.4.0-alpha.13/src/thumbnail.rs`、`src/container.rs:118`
- glycin 的 RAW loader（用 libopenraw）：<https://github.com/GNOME/glycin/blob/main/README.md>
- `image` 0.25.10 的 u16→u8／f32→u8：`src/color.rs:524-549`

**本機實測**
- 建置／大小／記憶體：`.worktrees/_scratch/research-raw/rawler-build.log`、`.worktrees/_scratch/research-raw/probe/`（`rawprobe`／`jpegprobe`／`mkjpeg`／`mapprobe`）
- 效能：`.worktrees/_scratch/research-raw/fixtures/`（`photo-real-3840.jpg`、`preview-1620.jpg`、`preview-6000.jpg`）＋ `.worktrees/_scratch/fixtures/photo-24mp.jpg`
