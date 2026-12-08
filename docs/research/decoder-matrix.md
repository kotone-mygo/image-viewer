# 各格式的解碼器與授權矩陣

> 對應 issue：[kotone-mygo/image-viewer#3](https://github.com/kotone-mygo/image-viewer/issues/3)
> 調查日期：**2026-12-08**。所有版本號均為當日實際查詢 crates.io／GitHub／上游 repo 所得，非憑記憶填寫。
> 方法：只採用 primary sources（crates.io registry metadata、上游 repo 的 `Cargo.toml`／source、官方 README、`LICENSE`／`COPYING` 檔）。凡屬工程判斷而非查證事實，會明確標示「工程判斷」。

---

## 0. TL;DR

1. **核心格式全數可由 `image` 0.25.10 純 Rust 覆蓋**，且預設 feature 已包含 AVIF（但 AVIF 解碼要 libdav1d，見下）。TIFF 有兩個實質缺口：YCbCr／CIELab photometric 不支援。
2. **AVIF 是唯一「核心清單裡卻無法純 Rust 解碼」的格式**：`image` 的 AVIF decoder 直接使用 `dav1d`（C）＋`mp4parse`。純 Rust 替代品 `rav1d` 自 2025-05 後無新 release。
3. **JPEG XL 由 `jxl-oxide` 0.12.6 純 Rust 支援**，且它依賴 `image` 0.25.8，與本專案的 `image` 版本同一 minor，可直接整合（含 ICC 支援）。
4. **HEIC 用 `libheif-rs` 3.0.0 → 系統 libheif ≥ 1.17**：libheif 本體 LGPL-3.0，HEIC 解碼需 libde265（LGPL-3）。不需 x265（GPL）除非要編碼。libheif 上游明示「單人維護、2026 年處理 89 個 security advisory、月募款 $41」→ **維護風險高**。
5. **RAW 建議 `rawler`（dnglab）而非 `rawloader`**：只有 `rawler` 提供 `preview_image()`／`thumbnail_image()` 與完整 demosaic pipeline；`rawloader` 的 `RawImage` **沒有 preview 欄位**，只給 raw pixels 與校正參數。兩者皆 LGPL-2.1。
6. **PSD 只有一個可用 crate（`psd` 0.3.5），且已停滯**（最後 release 2024-01、最後 commit 2025-01、不支援 PSB、flatten 忽略 blend mode）。合成平面圖可讀，但限制要寫進 spec。
7. **PDF 建議 `pdfium-render` 0.9.7＋預編 `libpdfium.so`**（pdfium BSD-3、binding MIT/Apache）當主路徑，`pdftoppm`（GPL-2）當 fallback；`mupdf` 是 AGPL-3.0，只有接受 AGPL 才用。
8. **影片 v1 建議 GStreamer（`gstreamer` 0.25.4，binding MIT/Apache）**走 `playbin3`＋`appsink`：play／pause／seek／volume／A/V sync 全部現成；`ffmpeg-next` 9.1.0 的 binding 本身在 maintenance mode，且要自行實作 A/V sync。
9. **v1 是個人使用、不散布**：GPL／AGPL／LGPL 在此情境下沒有散布義務。但架構要標記每個 backend 的授權，未來若要散布才不需要重寫（詳見 §2）。

---

## 1. 版本快照（2026-12-08 查詢）

crates.io 版本／最後更新日／license 均取自 registry API；native library 版本取自 upstream release 或 tag。

### 1.1 Rust crates

| Crate | 最新版 | 最後更新 | License | Repo |
|---|---|---|---|---|
| `image` | 0.25.10 | 2026-03-10 | MIT OR Apache-2.0 | [image-rs/image](https://github.com/image-rs/image) |
| `image-webp` | 0.2.5 | 2026-12-02 | MIT OR Apache-2.0 | [image-rs/image-webp](https://github.com/image-rs/image-webp) |
| `png` | 0.18.1 | 2026-02-14 | MIT OR Apache-2.0 | [image-rs/image-png](https://github.com/image-rs/image-png) |
| `tiff` | 0.11.3 | 2026-02-10 | MIT | [image-rs/image-tiff](https://github.com/image-rs/image-tiff) |
| `zune-jpeg` | 0.5.15（0.5.16-rc3） | 2026-10-19 | MIT OR Apache-2.0 OR Zlib | [zune-image](https://github.com/etemesi254/zune-image) |
| `qoi` | 0.4.1 | 2022-10-16 | MIT OR Apache-2.0 | [qoi-rust](https://github.com/aldanor/qoi-rust) |
| `jxl-oxide` | 0.12.6 | 2026-05-29 | MIT OR Apache-2.0 | [tirr-c/jxl-oxide](https://github.com/tirr-c/jxl-oxide) |
| `rav1d` | 1.1.0 | **2025-05-07** | BSD-2-Clause | [memorysafety/rav1d](https://github.com/memorysafety/rav1d) |
| `ravif` | 0.13.0 | 2026-01-19 | BSD-3-Clause | [kornelski/cavif-rs](https://github.com/kornelski/cavif-rs) |
| `avif-parse` | 2.1.0 | 2026-03-27 | MPL-2.0 | [kornelski/avif-parse](https://github.com/kornelski/avif-parse) |
| `libheif-rs` | 3.0.0 | 2026-08-18 | MIT | [Cykooz/libheif-rs](https://github.com/Cykooz/libheif-rs) |
| `rawloader` | 0.37.2 | 2026-08-15 | LGPL-2.1 | [pedrocr/rawloader](https://github.com/pedrocr/rawloader) |
| `rawler` | 0.8.0 | 2026-08-30 | LGPL-2.1 | [dnglab/dnglab](https://github.com/dnglab/dnglab) |
| `psd` | 0.3.5 | **2024-01-04** | MIT OR Apache-2.0 | [chinedufn/psd](https://github.com/chinedufn/psd) |
| `resvg` / `usvg` | 0.51.0 | 2026-12-07 | Apache-2.0 OR MIT | [linebender/resvg](https://github.com/linebender/resvg) |
| `tiny-skia` | 0.12.0 | 2026-02-02 | BSD-3-Clause | [linebender/tiny-skia](https://github.com/linebender/tiny-skia) |
| `fontdb` | 0.24.0 | 2026-07-29 | MIT | [RazrFalcon/fontdb](https://github.com/RazrFalcon/fontdb) |
| `pdfium-render` | 0.9.7 | 2026-12-06 | MIT OR Apache-2.0 | [ajrcarey/pdfium-render](https://github.com/ajrcarey/pdfium-render) |
| `mupdf` | 0.8.0 | 2026-06-22 | **AGPL-3.0** | [messense/mupdf-rs](https://github.com/messense/mupdf-rs) |
| `ffmpeg-next` | 9.1.0 | 2026-11-11 | WTFPL（binding） | [zmwangx/rust-ffmpeg](https://github.com/zmwangx/rust-ffmpeg) |
| `gstreamer` | 0.25.4 | 2026-09-21 | MIT OR Apache-2.0 | [gstreamer-rs](https://gitlab.freedesktop.org/gstreamer/gstreamer-rs) |
| `cpal` | 0.18.2 | 2026-08-16 | Apache-2.0 | [RustAudio/cpal](https://github.com/RustAudio/cpal) |
| `rodio` | 0.23.0 | 2026-10-11 | MIT OR Apache-2.0 | [RustAudio/rodio](https://github.com/RustAudio/rodio) |
| `symphonia` | 0.6.1 | 2026-08-13 | MPL-2.0 | [pdeljanov/Symphonia](https://github.com/pdeljanov/Symphonia) |
| `kamadak-exif` | 0.6.2 | 2026-11-05 | BSD-2-Clause | [kamadak/exif-rs](https://github.com/kamadak/exif-rs) |
| `lcms2` | 6.3.0 | 2026-11-18 | MIT | [kornelski/rust-lcms2](https://github.com/kornelski/rust-lcms2) |
| `moxcms` | 0.9.2 | 2026-11-07 | BSD-3-Clause OR Apache-2.0 | [awxkee/moxcms](https://github.com/awxkee/moxcms) |
| `dav1d`（-rs） | 0.12.1 | 2026-11-28 | MIT（binding） | [rust-av/dav1d-rs](https://github.com/rust-av/dav1d-rs) |

### 1.2 Native libraries

| Library | 版本／狀態 | License | 來源 |
|---|---|---|---|
| libheif | **1.23.7**（2026-10-26） | **LGPL-3.0**（sample apps MIT） | [releases](https://github.com/strukturag/libheif/releases/tag/v1.23.7)、[COPYING](https://github.com/strukturag/libheif/blob/master/COPYING) |
| libde265（HEIC 解碼） | 持續維護 | LGPL-3.0 | [COPYING](https://github.com/strukturag/libde265/blob/master/COPYING) |
| dav1d（AV1） | **1.5.5**（2026-11-16） | BSD-2-Clause | [tags](https://code.videolan.org/videolan/dav1d/-/tags) |
| libavif | **1.4.2** | BSD-2-Clause（類） | [AOMediaCodec/libavif](https://github.com/AOMediaCodec/libavif) |
| LibRaw | **0.22.3**（2026-10-26） | LGPL-2.1 **或** CDDL-1.0 雙授權 | [COPYRIGHT](https://github.com/LibRaw/LibRaw/blob/master/COPYRIGHT) |
| rawspeed | **v3.6**（tag） | LGPL-2.1 | [LICENSE](https://github.com/darktable-org/rawspeed/blob/develop/LICENSE) |
| pdfium | 無 tag，rolling；binary **chromium/8193**（2026-11-30） | BSD-3-Clause | [LICENSE](https://github.com/chromium/pdfium/blob/main/LICENSE)、[pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases) |
| MuPDF | 隨 `mupdf-sys` 從 source 建置 | **AGPL-3.0** | [COPYING](https://github.com/ArtifexSoftware/mupdf/blob/master/COPYING) |
| poppler | 26.12 系列（master `CMakeLists.txt` 標 `26.12.90`） | **GPL-2.0** | [COPYING](https://gitlab.freedesktop.org/poppler/poppler/-/raw/master/COPYING) |
| FFmpeg | **9.1** | **LGPL-2.1+**（預設）；`--enable-gpl` 後變 GPL-2+ | [LICENSE.md](https://github.com/FFmpeg/FFmpeg/blob/master/LICENSE.md) |
| GStreamer | 1.2x 系列（binding 0.25.4） | LGPL-2.1（core） | [gstreamer.freedesktop.org](https://gstreamer.freedesktop.org/) |

---

## 2. 先決條件：授權情境

map issue 的約束寫明「**個人使用；先不做散布**」。這一點直接決定 GPL 家族能不能用：

- **不散布**（自己編自己用）→ 沒有 GPL／AGPL／LGPL 的散布條款義務，MuPDF（AGPL）、poppler（GPL-2）、x265（GPL）在 v1 全部可用。
- **一旦散布 binary**（哪怕只是給朋友 AppImage）→ LGPL 的 static linking 需要提供可重新連結的 object files；AGPL／GPL backend 會把整個程式拉進來。Rust 預設 static link，這點特別痛。

**建議**：v1 就照「不散布」設計，但在 backend 分層裡把授權當成 feature 標記（§9），讓未來散布時可以只留 MIT／Apache／BSD 的組合。**不要把 AGPL 的東西做成不可替換的預設值。**

---

## 3. 核心格式：`image` 0.25.10 實際覆蓋範圍

`image` 的 `default = ["rayon", "default-formats"]`，而 `default-formats` 為
`["avif", "bmp", "dds", "exr", "ff", "gif", "hdr", "ico", "jpeg", "png", "pnm", "qoi", "tga", "tiff", "webp"]`
（[Cargo.toml v0.25.10](https://github.com/image-rs/image/blob/v0.25.10/Cargo.toml)）。

官方格式表（[src/lib.rs L196–L213](https://github.com/image-rs/image/blob/v0.25.10/src/lib.rs#L196-L213)）重點：

| Feature | 格式 | 官方備註 |
|---|---|---|
| `jpeg` | JPEG | 走 `zune-jpeg` + `zune-core` |
| `png` | PNG | 走 `png` 0.18 |
| `webp` | WebP | **「Only lossless encoding is currently supported」**（編碼端限制，解碼端可讀 lossy） |
| `gif` | GIF | 走 `gif` 0.14 + `color_quant` |
| `bmp` / `ico` / `qoi` / `tiff` | 對應格式 | `ico = ["bmp", "png"]` |
| `avif` | AVIF | **「Decoding requires the `avif-native` feature, uses the libdav1d C library」** |
| `dds` | DDS | 只解碼 |

**關鍵事實：`image` 沒有 JPEG XL、HEIC、PSD、SVG、PDF、RAW、影片。** 這七類都必須外掛。

### 3.1 逐格式細節與限制

- **JPEG**：`zune-jpeg` 純 Rust。額外有兩個對檢視器很有用的能力：**reduced-IDCT（`n/8`，n=1..7）**可只解出 1/2、1/4 尺寸（適合縮圖與 zoom-out 快取），以及與 libjpeg-turbo 一致的 chroma upsampling 行為（[zune-jpeg README](https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg)）。→ 工程判斷：這讓「先粗解再細解」的漸進式顯示變成可能，值得寫進 v1 管線。
- **PNG／APNG**：`png` 0.18 明示「Also supports APNG」，pure Rust、無 unsafe、OSS-Fuzz（[README](https://github.com/image-rs/image-png/blob/master/README.md)）。但 **`image` 沒有把 APNG 動畫暴露成 `AnimationDecoder`**——`image` 的動畫 API 只有 GIF（見下）。APNG 動畫要直接用 `png` crate 的 APNG API。
- **WebP 動畫**：`image-webp` 的 `WebPDecoder` 提供 `is_animated()`、`num_frames()`、`loop_count()`、`read_frame(&mut buf) -> Result<u32, _>`（回傳該 frame 的毫秒數）（[decoder.rs L743–L758](https://github.com/image-rs/image-webp/blob/main/src/decoder.rs#L743-L758)）。→ 動畫 WebP 可做，但要自己接 frame loop；注意 `read_frame` **在非動畫檔上會 panic**（原始碼 `assert!(self.is_animated())`），呼叫前必須先檢查。
- **GIF**：`image` 的 `GifDecoder` 實作 `AnimationDecoder`，且**在 crate 內部就把 frame 合成到 full canvas 並處理 disposal method**，回傳的 `Frame` 一律 `(0,0)` 對齊（[src/codecs/gif.rs L385–L424](https://github.com/image-rs/image/blob/v0.25.10/src/codecs/gif.rs#L385-L424)）。→ 這是好消息：GIF 播放不需自己寫 compositor。
- **TIFF**：`tiff` 0.11.3 支援 multipage、**BigTIFF**、incremental decoding，壓縮支援 None／LZW／Deflate／PackBits／Fax4／JPEG／ZSTD（解碼）。**不支援 YCbCr 與 CIELab photometric interpretation，也不支援 `ExtraSamples` tag**（[README](https://github.com/image-rs/image-tiff/blob/main/README.md)）。→ 這是「開不了某些掃描／相機 TIFF」的真實風險，spec 要寫明「不支援時顯示明確錯誤」。
- **ICO**：`IcoDecoder::new` 用 `best_entry()` 選 **bits_per_pixel 最高、其次面積最大** 的 entry（[ico/decoder.rs L194–L210](https://github.com/image-rs/image/blob/v0.25.10/src/codecs/ico/decoder.rs#L194-L210)）。→ 不需要自己做多尺寸選擇。
- **QOI**：`qoi` 0.4.1，2022 年後未更新，但格式本身凍結，屬「完成即停更」。可用。

### 3.2 `image` 提供的統一 metadata 介面

`ImageDecoder` trait 的 provided methods 包含 **`icc_profile()`、`exif_metadata()`、`orientation()`、`iptc_metadata()`、`xmp_metadata()`**、`original_color_type()`、`set_limits()`
（[docs.rs `ImageDecoder` 0.25.10](https://docs.rs/image/0.25.10/image/trait.ImageDecoder.html)）。

→ 工程判斷：這是 backend 抽象的重要依據。**自訂 backend 若能回傳 ICC 與 EXIF orientation，就能讓「依 EXIF 自動轉正」與「v1 只假設 sRGB」的處理路徑統一**，不必為每個格式寫一套。

### 3.3 動畫支援對照（v1 需求：GIF／APNG／WebP 可播放與暫停）

| 格式 | 解碼 API | 是否現成 | 備註 |
|---|---|---|---|
| GIF | `image::codecs::gif::GifDecoder` + `AnimationDecoder` | ✅ 現成，含 compositing／disposal | 直接用 |
| WebP（動畫） | `image_webp::WebPDecoder` 的 frame API | ⚠️ 需自寫 frame loop | 同上，但 decoder 有 canvas/dispose 邏輯（[decoder.rs](https://github.com/image-rs/image-webp/blob/main/src/decoder.rs)） |
| APNG | `png` crate 的 APNG API | ⚠️ 需自寫 frame loop | `image` 未暴露；舊 `apng` crate 0.3.4 停在 2024-02，不建議 |

暫停／播放只是 UI 時鐘問題（記住 `frame_index` + `instant`），與 decoder 無關。

---

## 4. 現代格式

### 4.1 AVIF

| 方案 | 角色 | License | 成本 | 結論 |
|---|---|---|---|---|
| `image` + `avif-native`（`dav1d` 0.11+ + `mp4parse`） | 解碼（still） | `image` MIT/Apache；dav1d **BSD-2** | 需 C toolchain 編 dav1d 或系統 libdav1d | ✅ **v1 首選** |
| `ravif` 0.13.0 | **只能編碼**（rav1e） | BSD-3 | 無 C 依賴（`nasm` 可選加速） | 與檢視器無關 |
| `avif-parse` 2.1.0 | 只解析 container，不解碼 | MPL-2.0 | 純 Rust | 只在需要讀 metadata 時用 |
| `libavif` 1.4.2 | 解碼＋編碼 | BSD-2 | 需 CMake 建置、依賴 dav1d/aom | 若同時要 HEIC（libheif）可共用 dav1d |
| `rav1d` 1.1.0 | 純 Rust AV1 解碼 | BSD-2 | 純 Rust | ⚠️ **2025-05 後無 release**，不建議當唯一路徑 |

證據：`image` 的 AVIF decoder 檔頭即 `use dav1d::{PixelLayout, ...}; use mp4parse::{read_avif, ...};`（[src/codecs/avif/decoder.rs](https://github.com/image-rs/image/blob/v0.25.10/src/codecs/avif/decoder.rs)），與 lib.rs 的說明一致。`image` 的 `avif` feature 本身只拉 `ravif` + `rgb`（編碼路徑），解碼 gate 在 `avif-native`
（[Cargo.toml](https://github.com/image-rs/image/blob/v0.25.10/Cargo.toml)）。

**風險**：`image` 的 AVIF 解碼路徑是「primary item + alpha」，透過 `read_avif` 讀主圖；**AVIF 動畫（sequence）不在這條路徑上**。若要 AVIF 動畫，需 libheif（支援 HEIF image sequences，見 [libheif README](https://github.com/strukturag/libheif#supported-features)）。v1 需求沒有列 AVIF 動畫，可延後。

### 4.2 JPEG XL

`jxl-oxide` 0.12.6：pure Rust、spec-conforming decoder（[README](https://github.com/tirr-c/jxl-oxide)）。

- 預設 `rayon` 多執行緒；`lcms2`／`moxcms` 兩個 ICC 整合 feature（前者加 C 依賴，後者純 Rust）；**`image` feature 提供 `jxl_oxide::integration::JxlDecoder` 直接接 `image` 的 `ImageReader`**。
- **版本相容性已核對**：`jxl-oxide` 0.12.6 的 `[dependencies.image] version = "0.25.8"`（[Cargo.toml](https://github.com/tirr-c/jxl-oxide/blob/main/crates/jxl-oxide/Cargo.toml)），與本專案的 `image` 0.25.10 同一 minor，不會出現兩份 `image`。
- 動畫：`JxlImage::render_frame(keyframe_index)` 存在，且 API 文件提到「animation keyframes」（[crates/jxl-oxide/src/lib.rs L634, L710](https://github.com/tirr-c/jxl-oxide/blob/main/crates/jxl-oxide/src/lib.rs)）→ 動畫 JXL 可支援，但 v1 未要求。
- **注意**：`jxl-encoder` 0.3.4 是 **AGPL-3.0-only**（[crates.io](https://crates.io/crates/jxl-encoder)）。檢視器不需要編碼；不要為了「另存 JXL」把它拉進來。

**風險**：`image` 本身沒有 JXL feature，`ImageReader::with_guessed_format()` 猜不到 JXL。必須在 backend 分派層用 magic（`\xFF\x0A` 或 ISO BMFF `jxl ` box）自己判斷。這是實作細節，不是阻塞。

### 4.3 HEIC／HEIF

- `libheif-rs` 3.0.0（MIT wrapper）→ 需要 **系統 libheif ≥ 1.17**，Linux 用 `pkg-config` 尋找；有 `embedded-libheif` feature 可靜態編 libheif，**但官方明示靜態版本不會一併靜態連結其 codec 依賴（libde265、libaom 等）**（[libheif-rs README](https://github.com/Cykooz/libheif-rs#system-dependencies)）。
- libheif 本體 **LGPL-3.0**，sample apps MIT（[COPYING](https://github.com/strukturag/libheif/blob/master/COPYING)）。
- HEIC 解碼預設用 **libde265**（LGPL-3）；AVIF 用 libaom／dav1d／svt-av1／rav1e（[README](https://github.com/strukturag/libheif#codecs)）。
- **x265 只在編碼時需要，且是 GPL**（README 原文：「note that x265 is GPL. An alternative to x265 is kvazaar (BSD)」）→ 檢視器不需要碰。
- 與 `image` 整合：`libheif-rs` 有 `image` feature，可 `register_all_decoding_hooks()` 把 HEIF 掛進 `image::ImageReader`（[README](https://github.com/Cykooz/libheif-rs#integration-with-image-crate)）。

**維護風險（必須寫進 spec 的風險欄）**：libheif README 在 2026-10 的 project status 明寫——「libheif 與 libde265 由**一位獨立開發者**維護、幾乎沒有經常性資金，**2026 年一年內要處理 89 個 security advisory**」（[libheif README](https://github.com/strukturag/libheif)，2026-10 的 project status 段落）。`libheif-rs` 本身 63 stars、6 個 open issue、最後 push 2026-08-18。

→ **HEIC 是 v1 裡「安全暴露面最大、上游最脆弱」的一塊**，建議放在可關閉的 feature，且解碼在獨立 thread／process 邊界內。

---

## 5. 重量級格式

### 5.1 RAW

| 方案 | 能力 | License | 機型覆蓋 | 風險 |
|---|---|---|---|---|
| **`rawler` 0.8.0**（dnglab） | **有 `preview_image()`／`thumbnail_image()`**、完整 demosaic pipeline（`imgop`／`pumps`／`cfa`） | LGPL-2.1 | dnglab 的 `SUPPORTED_CAMERAS.md`；含 CR3／RAF／NEF／ARW 等 | **API 未穩定、不遵循 SemVer**（README 明寫）；alpha 狀態 |
| `rawloader` 0.37.2 | 只抽 raw pixels + 校正參數（black/white level、WB、CFA、crops、color matrix），**無 demosaic、無 preview** | LGPL-2.1 | 自維護清單（CR2／NEF／ARW／RAF／DNG…） | 需自己寫 demosaic；**無 preview 欄位** |
| LibRaw 0.22.3（FFI） | 業界事實標準，含 dcraw 系 demosaic（含 DCB/FBDD，BSD-3-like） | **LGPL-2.1 或 CDDL-1.0** 雙授權 | 最廣 | 需 C++ FFI、`libraw-rs` 0.0.4 停在 2021（勿用） |
| rawspeed v3.6（FFI） | darktable 的 loader（只負責載入，不做 demosaic） | LGPL-2.1 | 很廣（darktable 相機庫） | C++／clang、無穩定 API、與 darktable 綁定 |

**關鍵證據（決定性）**：`rawloader` 的 `RawImage` 欄位是 `make`／`model`／`clean_make`／`clean_model`／`width`／`height`／`cpp`／`wb_coeffs`／`whitelevels`／`blacklevels`／`xyz_to_cam`／`cfa`／`crops`／`blackareas`／`orientation`／`data`——**沒有 preview**
（[src/decoders/image.rs](https://github.com/pedrocr/rawloader/blob/master/src/decoders/image.rs#L7-L43)）。
而 `rawler` 有 `extract_preview_pixels()`／`extract_thumbnail_pixels()`，底層呼叫 `decoder.preview_image(&rawfile, params)`，回傳 `DynamicImage`
（[rawler/src/analyze.rs L228–L264](https://github.com/dnglab/dnglab/blob/main/rawler/src/analyze.rs#L228-L264)）。

→ map 要求「**RAW 預設快速預覽、可切高品質 demosaic**」＝兩個階段。`rawler` 一個 crate 就能同時給這兩階段；`rawloader` 只能給第二階段且要自己補 demosaic。**建議 `rawler`**。

**效能備註（工程判斷）**：RAW 快速預覽的本質是「讀檔內嵌的 JPEG preview」（現代機型多為 full-size），成本是 JPEG decode 級別；高品質 demosaic 則是數千萬像素的運算，必須丟到背景 thread 並支援取消。這也是為什麼 preview 與 develop 要是兩個 API，而不是一個 `decode()`。

**未驗證**：我沒有實測 `rawler` 對各機型的 preview 成功率與開發速度；`SUPPORTED_CAMERAS.md` 是 capability 清單，不等於 preview 一定存在（部分機型只有 thumbnail）。

### 5.2 PSD

`psd` 0.3.5 是 crates.io 上唯一成熟的 PSD parser。

- **合成圖可讀**：`Psd::rgba()` 直接回傳檔內 flattened image data 的 RGBA（[src/lib.rs L266–L276](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L266-L276)）→ 滿足「顯示合成平面圖」。
- **`flatten_layers_rgba()` 忽略 blend mode**，原始碼註解：「TODO: Take the layer's blend mode into account... Right now we just use ONE_MINUS_SRC_ALPHA blending regardless of the layer」（[src/lib.rs L195–L203](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L195-L203)）→ **不要用它做「顯示合成圖」**，要用 `rgba()` 讀檔內合成結果。
- **不支援 PSB**（Photoshop Large Document）：文件明寫「We do not currently support PSB」（[src/lib.rs L60–L66](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L60-L66)）。
- 16-bit 路徑有已知怪異行為，原始碼註解提到「For 16 bit grayscale images I'm sometimes seeing two channels」（[src/lib.rs L298–L303](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L298-L303)）。
- **維護狀態**：最後 release 2024-01-04、最後 commit 2025-01-30、33 個 open issue（GitHub API）→ 近兩年無實質活動。

**風險**：Photoshop 若以「Maximize Compatibility 關閉」儲存，檔內的 composite image data 可能不存在／不完整 → `rgba()` 得到空白。這一點我**沒有**在 `psd` crate 的程式碼裡找到明確的偵測（`generate_rgba` 不檢查資料段是否為空），屬未驗證但高可能性的失敗模式，spec 應要求「解碼結果若全透明／尺寸不符則回報明確錯誤」。

**替代方案（工程判斷）**：若 v1 後期 PSD 問題多，外部 `magick`（ImageMagick，Apache-2.0）轉出一張 composite PNG 是低風險 fallback，但會引入外部程序依賴。

### 5.3 SVG

`resvg` 0.51.0（＋`usvg` 0.51.0）純 Rust，最終 binary 內無非 Rust 程式碼，renderer 是 `tiny-skia`
（[README](https://github.com/linebender/resvg)）。

- **覆蓋率**：官方定位是「**static** SVG subset」，明確不支援 `a`／`script`／`view`／`cursor`、events、animations；SVG Tiny 1.2 不支援；SVG 2 持續補（[README §SVG support](https://github.com/linebender/resvg#svg-support)）。官方有 ~1600 個 regression test 與公開的 support table（[svg-support-table](https://linebender.org/resvg-test-suite/svg-support-table.html)）。
- **字型**：`usvg` 的預設 feature 是 `["svgz","text","system-fonts","memmap-fonts","writer"]`；`text` 會把文字轉成 path（增加約 400KiB binary），`system-fonts = ["fontdb","fontdb/fs","fontdb/fontconfig"]` → **Linux 上透過 fontconfig 找系統字型**（[usvg/Cargo.toml](https://github.com/linebender/resvg/blob/main/crates/usvg/Cargo.toml)）。
- 官方也明說「No native text rendering」——不用系統的 text stack，而是自己 shape（`harfrust`＋`skrifa`）再轉 path，這是為了跨平台可重現性（[README](https://github.com/linebender/resvg#limitations)）。

**風險**：SVG 內文字若指定了系統沒有的字型，會 fallback 或空白；動畫 SVG（SMIL／CSS animation）**不會動**。v1 需求只要求「靜態渲染」，符合。

### 5.4 PDF

| 方案 | 形式 | License | Build 成本 | 渲染品質 | 多頁 API |
|---|---|---|---|---|---|
| **`pdfium-render` 0.9.7** | **runtime 綁定動態庫**（`libpdfium.so`） | binding MIT/Apache；**pdfium 本體 BSD-3** | 需自備 binary（[pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases)，最新 chromium/8193，2026-11-30） | Chrome 的 PDF 引擎，最高 | `document.pages().iter()`、`page.render_with_config(&PdfRenderConfig)` |
| `mupdf` 0.8.0 | `mupdf-sys` **從 source 建 MuPDF** | **AGPL-3.0** | 最重（C/C++ 大樹，可關 feature 縮小） | 極佳；**有 bundled Noto/Droid/SIL 字型 provider**（CJK fallback 友善） | 完整 |
| `poppler`／`pdftoppm` | **外部程序** | **GPL-2.0** | 零（發行版套件 `poppler-utils`） | 好（Cairo 後端 `pdftocairo`） | 每頁一次 process，或 `pdftoppm -f -l` 批次 |

證據：`pdfium-render` README 明寫「binds to a Pdfium library **at run-time**」、不代為建置 pdfium（[README](https://github.com/ajrcarey/pdfium-render#dynamic-linking)），且 **Pdfium 本身不保證 thread safety，crate 用 mutex 序列化所有呼叫**（[README §Multi-threading](https://github.com/ajrcarey/pdfium-render#multi-threading)）。MuPDF 的 AGPL 由 `COPYING` 與 crates.io license 欄位雙重確認；`mupdf-rs` README 也載明可選 `bundled-fonts-noto`／`droid`／`sil` 與 `base14-fonts`。

**結論**：v1 用 `pdfium-render`＋預編 `libpdfium.so`。理由：(a) BSD-3 不會污染授權；(b) 渲染品質與 Chrome 一致；(c) 動態庫可替換／升級，不必重編 Rust。fallback 用 `pdftoppm`（GPL-2，個人使用無礙）處理「pdfium 載入失敗」或 sandbox 受限的情況。

**對「PDF 可縮放」需求的對應**：`PdfRenderConfig` 有 `set_fixed_size()`／`set_fixed_width()`／`set_fixed_height()`／`scale_page_to_bitmap()`，可直接把「目標 viewport 尺寸」交給 pdfium 渲染，而不必先渲染再縮放（[README changelog 0.8.37/0.8.36 段](https://github.com/ajrcarey/pdfium-render)）。→ 縮放品質優於 bitmap scaling，這也是選 pdfium 而非 CLI 的主要理由之一（CLI 每次縮放都要重跑 process）。

**未驗證**：pdfium 對「非嵌入 CJK 字型」的處理我沒有實測。MuPDF 有 bundled CJK 字型 provider（有 primary source），pdfium 沒有對應宣告 → 若使用者常開中文 PDF，MuPDF 反而更穩。這點要在 spec 標為「待用真實檔案驗證」。

### 5.5 影片

三個路線的本質差異：**誰負責 A/V sync 與 seek。**

| 方案 | 解碼 | A/V sync | Seek | Build／執行成本 | License |
|---|---|---|---|---|---|
| **GStreamer（`gstreamer` 0.25.4 + `playbin3` + `appsink`）** | plugins（含 libav） | **現成**（pipeline clock） | 現成（`SeekFlags`） | 需系統 GStreamer＋plugins；binding 純 Rust | binding MIT/Apache；core LGPL-2.1 |
| `ffmpeg-next` 9.1.0 | 系統 FFmpeg libs | **自己寫** | 自己寫（`av_seek_frame`／`-ss` 等價邏輯） | 需 FFmpeg dev libs＋pkg-config | binding **WTFPL**；FFmpeg LGPL-2.1+ |
| 外部 `ffmpeg` process pipe rawvideo | 外部 binary | 自己寫 | `ffmpeg -ss`（可 fast seek） | 零 build 成本、零 FFI | FFmpeg LGPL（binary 由發行版提供） |

- `ffmpeg-next` 的 README **自述在 maintenance mode**：「This crate is currently in maintenance mode... Any PR to improve existing API is unlikely to be merged」，並提到版本對應 FFmpeg 3.4–8.0（該敘述略舊；crates.io 顯示 9.0.0 於 2026-08-05、9.1.0 於 2026-11-11 發布，與 FFmpeg 9.0／9.1 同步）。
- GStreamer 的 seek 語意與 pipeline clock 是本專案最不該自己重造的部分（[GStreamer seeking design](https://gstreamer.freedesktop.org/documentation/additional/design/seeking.html)）；`playbin3` 直接把 play／pause／volume／seek 映射成 property／method。授權：binding MIT/Apache，**GStreamer 本體 LGPL-2.1**（[gstreamer-rs README §LICENSE](https://github.com/GStreamer/gstreamer-rs/blob/main/README.md#license)）。
- 若走「自己解碼＋自己播音」，音訊端有兩條路：`cpal` 0.18.2（低階，自己管 ring buffer／clock）或 `rodio` 0.23.0（高階 mixer）；純 Rust 解碼可用 `symphonia` 0.6.1（MPL-2.0，支援 MP3／AAC／FLAC／Vorbis 等）。
- 外部 `ffmpeg` pipe 的優點是零 FFI、零 build 依賴；缺點是 **seek 精度與 A/V sync 都要自己做**，且每個 seek 要重開 process（`-ss` 前後位置語意不同，見 [ffmpeg 文件](https://ffmpeg.org/ffmpeg.html#Main-options)）。對「可播放／暫停／seek／音量」的 v1 需求，這是**最多坑、最少回報**的路線。

**建議**：v1 影片＝**GStreamer `playbin3` + `appsink`（video）＋ 內建 audio sink（volume 用 `playbin.volume`）**。若擔心 GStreamer 未安裝，fallback 是「靜態抽一張 frame 當預覽」（外部 `ffmpeg -frames:v 1`），而不是自己實作播放。`ffmpeg-next` 保留為「需要 frame-accurate 或 filter graph」時的進階 feature。

**風險**：GStreamer 的 `appsink` 到 GPU texture 的 upload 路徑要自己接（依 UI 框架而定）；4K／10-bit 影片的格式協商（`video/x-raw,format=RGBA`）可能失敗 → 需 `videoconvert`。這些是整合工作，不是研究未知。

---

## 6. 輔助：EXIF、ICC、色彩轉換

- **EXIF**：`kamadak-exif` 0.6.2（BSD-2-Clause，pure Rust）。文件明寫「It can also read Exif data directly from some image formats **including TIFF, JPEG, HEIF, PNG, and WebP**」（[src/lib.rs](https://github.com/kamadak/exif-rs/blob/master/src/lib.rs)），入口是 `Reader::read_from_container`。→ 對「依 EXIF 自動轉正」足夠；RAW 的 EXIF 由 `rawler`／`rawloader` 自己給。
  - 替代：`rexif` 0.7.6（MIT）偏「快速抽特定欄位」。
- **ICC**：
  - v1 只假設 sRGB（map issue 的 Out of scope 已排除色彩管理）→ **不需要 ICC 引擎**。但 `image` 已能給 `icc_profile()` bytes，**先存下來、不要丟**，未來接上才不用重解碼。
  - 若要接：`lcms2` 6.3.0（MIT wrapper，連結 Little CMS，C 依賴）或 **`moxcms` 0.9.2（BSD-3/Apache，純 Rust）**。`jxl-oxide` 兩者都支援。
- **色彩轉換**：`image` 有 `DynamicImage` 轉 `Rgba8`；JPEG／AVIF 的 YCbCr→RGB 已在 decoder 內處理（`image` 的 AVIF decoder 自己實作 BT.709／BT.470／YCgCo 等矩陣，見 [avif/decoder.rs L250–L305](https://github.com/image-rs/image/blob/v0.25.10/src/codecs/avif/decoder.rs#L250-L305)）。→ **v1 不要自己做色彩轉換**，交給 decoder。

---

## 7. 主矩陣：格式 → 方案 → 授權 → build 成本 → 風險

「build 成本」= 從 `cargo build` 到能跑的額外前置條件。🔴 高／🟡 中／🟢 低。

| 格式 | 建議方案（v1） | 授權 | Build 成本 | 風險 |
|---|---|---|---|---|
| JPEG | `image`（`zune-jpeg`） | MIT/Apache | 🟢 純 Rust | 低；有 reduced-IDCT 可加速縮圖 |
| PNG／APNG | `image`（`png` 0.18） | MIT/Apache | 🟢 | APNG **動畫**需直接用 `png` crate，`image` 未暴露 |
| WebP | `image`（`image-webp` 0.2.5） | MIT/Apache | 🟢 | 動畫需自寫 frame loop；`image` 的 WebP **編碼**只支援 lossless（v1 不編碼，無礙） |
| GIF | `image`（`gif`） | MIT/Apache | 🟢 | 低；compositing 已內建 |
| BMP | `image` | MIT/Apache | 🟢 | 低 |
| TIFF | `image`（`tiff` 0.11.3） | MIT | 🟢 | 🟡 **YCbCr／CIELab photometric 與 ExtraSamples 不支援** |
| ICO | `image`（`ico`） | MIT/Apache | 🟢 | 低；多尺寸自動選最佳 |
| QOI | `image`（`qoi`） | MIT/Apache | 🟢 | 低（crate 停更但格式凍結） |
| AVIF（still） | `image` + `avif-native`（**dav1d**, C） | MIT/Apache + **BSD-2** | 🟡 需 dav1d（系統套件或 vendored build） | 🟡 C 依賴；AVIF **動畫**不支援 |
| JPEG XL | `jxl-oxide` 0.12.6（`image` feature） | MIT/Apache | 🟢 純 Rust | 🟡 需自寫 magic 偵測（`image` 無 JXL feature） |
| HEIC／HEIF | `libheif-rs` 3.0.0 → **libheif ≥1.17 + libde265** | **LGPL-3.0** | 🔴 pkg-config＋系統 libheif／libde265；靜態連結不含 codec | 🔴 **上游單人維護、2026 年 89 個 advisory**；wrapper 63★ |
| RAW（預覽＋develop） | `rawler` 0.8.0（dnglab） | **LGPL-2.1** | 🟢 純 Rust（JXL 壓縮才需 libjxl，可選） | 🟡 API 未穩定／不遵循 SemVer；部分機型僅 thumbnail |
| PSD | `psd` 0.3.5（讀 `rgba()` composite） | MIT/Apache | 🟢 純 Rust | 🔴 停滯（2024-01 release、2025-01 commit）；**無 PSB**；無 composite 時無法偵測 |
| SVG | `resvg`/`usvg` 0.51.0 | Apache/MIT | 🟢 純 Rust（+fontconfig 讀系統字型） | 🟢 低；僅 static subset，動畫／script 不支援 |
| PDF | `pdfium-render` 0.9.7 + 預編 `libpdfium.so` | MIT/Apache + **BSD-3** | 🟡 需手動取得／散布 pdfium binary（~20MB） | 🟡 非 thread-safe（mutex 序列化）；CJK 未嵌入字型未驗證 |
| PDF（fallback） | `pdftoppm`／`pdftocairo` 外部程序 | **GPL-2.0** | 🟢 套件安裝 | 🟢 低；每頁一次 process |
| 影片（播放） | `gstreamer` 0.25.4（`playbin3`+`appsink`） | MIT/Apache（binding）+ LGPL-2.1（core） | 🟡 需系統 GStreamer 與 plugins | 🟡 appsink→GPU 上傳自接；格式協商需 `videoconvert` |
| 影片（進階／frame-accurate） | `ffmpeg-next` 9.1.0 | WTFPL（binding）+ **LGPL-2.1+**（FFmpeg） | 🟡 FFmpeg dev libs | 🟡 binding 自述 maintenance mode；A/V sync 自寫 |
| 影片（最低成本 fallback） | 外部 `ffmpeg` pipe／抽單張 | LGPL-2.1+ | 🟢 零 build | 🟡 seek／A/V sync 全自寫 |
| 音訊（若不使用 GStreamer） | `symphonia`（解碼）+ `cpal`／`rodio` | MPL-2.0／Apache-2.0／MIT | 🟢 | 🟡 時鐘與 A/V sync 自寫 |
| EXIF 轉正 | `kamadak-exif` 0.6.2 | BSD-2 | 🟢 | 🟢 低 |
| ICC（v1 不做） | `moxcms`（純 Rust）或 `lcms2` | BSD-3/Apache 或 MIT | 🟢／🟡 | 🟢 v1 out of scope；先保留 bytes |

---

## 8. Backend 分層建議

分層依據是「**依賴形態**」而非「格式重要性」——因為依賴形態決定 build 成本、授權污染範圍與失敗模式（panic 會不會拖垮 UI）。

```
Tier 0  純 Rust、永遠編入（default features）
        image 0.25（jpeg/png/gif/bmp/tiff/ico/qoi/webp）
        jxl-oxide 0.12（image feature）
        resvg + usvg（static SVG）
        kamadak-exif（orientation）
        → 無 C 依賴、無外部程序、可 fuzz、panic 可 catch

Tier 1  純 Rust 但語意較重（feature = "raw" / "psd"）
        rawler（RAW preview + develop）
        psd（PSD composite）
        → 仍是 in-process；LGPL 標記；高 CPU 需 worker thread + 取消

Tier 2  動態庫（feature = "avif" / "heic" / "pdf"）
        image + avif-native（dav1d）        BSD-2
        libheif-rs（HEIC）                  LGPL-3
        pdfium-render（PDF）                BSD-3
        → 載入失敗要能優雅降級（缺 .so 不是 crash，是「此格式不可用」）

Tier 3  外部程序（feature = "pdf-cli" / "video-fallback" / "raw-cli"）
        pdftoppm / pdftocairo
        ffmpeg（抽單張、轉檔 fallback）
        → 一律走 subprocess + timeout + 白名單參數

Tier 4  串流管線（feature = "video"）
        gstreamer playbin3 + appsink → 獨立的 playback session 物件
        → 生命週期與 UI frame loop 解耦；seek 是 async 且有 state machine
```

**Trait 設計要點（給實作票的輸入）**：

1. **不要用 `decode(path) -> Image` 這種 single-shot trait。** PDF 要換頁、影片要 seek、RAW 要「先 preview 後 develop」、動畫要逐 frame——這些都不是一次解碼。建議兩個 trait：
   - `StillDecoder`：`fn decode(&self, opts: DecodeOptions) -> Result<Frame>`，用於 Tier 0／1。
   - `DocumentDecoder`：`fn page_count(&self)`、`fn render_page(&self, index, scale) -> Result<Frame>`、`fn frame_delay(&self, index)`；PDF／影片／動畫／多頁 TIFF 都實作它。
2. **`Frame` 要帶 `icc_profile: Option<Vec<u8>>` 與 `orientation: Orientation`**，對齊 `image::ImageDecoder` 的 provided methods，讓 Tier 0 與 Tier 2 在同一條路徑上。
3. **每個 backend 宣告 `Capability`**（可解碼格式清單、是否支援動畫、是否支援多頁、是否需要外部資源），讓目錄清單的「過濾不可開啟檔案」與錯誤訊息不必 hardcode。
4. **錯誤要分級**：`Unsupported`（格式不認識）／`Unavailable`（缺 .so／缺程序）／`Corrupt`（解碼失敗）／`ResourceLimit`（尺寸上限）。`image` 已有 `UnsupportedError`／`LimitError` 可對映。
5. **panic 隔離**：Tier 1／2 的解碼一律在 `std::panic::catch_unwind` 的 worker 內（C 庫的 abort 無法救，但 Rust parser 的 panic 可以）。

---

## 9. 建議

1. **核心九格式（JPEG／PNG／WebP／GIF／BMP／TIFF／ICO／QOI）全部走 `image` 0.25.10，不引入第二個 decoder。** 只有 APNG 動畫例外——直接用 `png` crate。
   - 建置時用 `default-features = false` + 明確列出要的格式 + `avif-native`，**不要吃 `image` 的預設 features**：預設清單包含 `avif`，而該 feature 會拉進 `ravif`（rav1e 編碼器），檢視器不需要、卻會顯著增加編譯時間與 binary 大小（[Cargo.toml](https://github.com/image-rs/image/blob/v0.25.10/Cargo.toml)）。
2. **AVIF 用 `image` 的 `avif-native`（dav1d）**。接受 C 依賴換取「與 JPEG 同一條 `ImageReader` 路徑」。不要用 `rav1d`（停滯），不要自己接 `libavif`（多一層 container 解析）。
3. **JPEG XL 用 `jxl-oxide` 0.12.6＋`image` feature**，版本相容已核對（依賴 `image` 0.25.8）。在分派層補 JXL magic 偵測。**不要**引入 `jxl-encoder`（AGPL）。
4. **HEIC 列為「可選 feature、預設關閉」**，理由是上游維護風險而非技術不可行。若開啟，文件要明寫「需系統 `libheif-dev` ≥1.17」。同時把 libheif 的 AVIF 能力當備援（它與 dav1d 共用）。
5. **RAW 用 `rawler`，並在 API 上就分成 `preview()` 與 `develop()` 兩階段**——前者必須是「瞬間」（讀內嵌 JPEG preview），後者丟背景 thread 且可取消。這是唯一能同時滿足 map 的「預設快速預覽」與「可切高品質 demosaic」的組合。
6. **PSD 用 `psd` 讀 `Psd::rgba()`（檔內 composite），不要用 `flatten_layers_rgba()`**（後者忽略 blend mode，會與 Photoshop 所見不一致）。spec 要寫明：不支援 PSB、無 composite 時報錯。
7. **PDF 用 `pdfium-render`＋預編 `libpdfium.so`**（BSD-3，可替換），`pdftoppm` 為 fallback。**不要用 `mupdf`**：AGPL-3.0 會讓整個 app 的授權選項歸零，除非未來明確接受。若日後發現 CJK PDF 是主要用例，再評估 MuPDF 的 bundled CJK 字型（那時授權問題可用「不散布」帶過）。
8. **影片用 GStreamer `playbin3` + `appsink`**，把「播放」當成一個與靜態影像管線平行的 session，不要試圖用 `image` 的 frame 模型去套影片。`ffmpeg-next` 只在需要 frame-accurate 抽格或 filter 時作為進階 feature。
9. **EXIF 用 `kamadak-exif`**（支援 JPEG／TIFF／PNG／WebP／HEIF），ICC 在 v1 只保留 bytes 不轉換（符合「v1 只假設 sRGB」）。
10. **每個 backend 用獨立 Cargo feature 隔開**，feature 名稱直接反映依賴形態（`avif-native`／`heic`／`pdf`／`pdf-cli`／`raw`／`psd`／`video`）。這讓「最小可跑 build」只有純 Rust Tier 0，也讓未來散布時可以只勾 MIT／Apache／BSD 的組合。

---

## 10. 風險

| # | 風險 | 影響 | 緩解 |
|---|---|---|---|
| R1 | **HEIC 上游脆弱**：libheif 單人維護、2026 年 89 個 advisory、月募款 $41；`libheif-rs` 僅 63★ | 安全暴露面最大；可能被迫頻繁升級或停用 | 預設關閉 feature；解碼隔離在 worker；版本鎖定並記錄 advisory 追蹤 |
| R2 | **PSD crate 停滯**（2024-01 release、2025-01 最後 commit）＋無 PSB＋無 composite 偵測 | 「顯示合成平面圖」在某些檔案失敗且無明確錯誤 | spec 明訂錯誤行為；必要時以外部 `magick` fallback |
| R3 | **TIFF photometric 缺口**（YCbCr／CIELab／ExtraSamples） | 部分掃描／相機 TIFF 無法開啟 | 明確 `Unsupported` 錯誤 + 「以外部工具開啟」提示 |
| R4 | **AVIF 需 C 依賴**（dav1d），且動畫 AVIF 不支援 | build 複雜度上升；AVIF 動畫（少見）缺 | Tier 2 隔離；動畫 AVIF 列 out of scope |
| R5 | **RAW API 未穩定**：`rawler` 自述不遵循 SemVer、alpha | 升級可能 breaking | 版本精確鎖定（`=0.8.0`）；在 adapter 層包一層自己的型別 |
| R6 | **PDF thread safety**：pdfium 非 thread-safe，crate 用 mutex 序列化 | 多頁預覽無法平行 | 單一 PDF worker thread；頁面渲染快取（LRU） |
| R7 | **pdfium binary 取得**：需自備 `libpdfium.so`（~20MB），無 crates.io 整合 | 首次建置麻煩；CI／打包要另外處理 | 建置腳本下載 + 版本 pin（chromium/8193）；標記為 optional feature |
| R8 | **影片格式協商**：appsink 拿到非 RGBA 格式會失敗 | 部分檔案黑畫面 | pipeline 內固定 `videoconvert` + caps filter；失敗時降級抽單張 |
| R9 | **LGPL／AGPL 授權污染**：目前「不散布」使 GPL 家族可用 | 未來若散布需重構 | 授權標記寫進 backend 註冊表；AGPL 元件（MuPDF）預設不引入 |
| R10 | **`image` 的 AVIF／WebP 編碼限制**（WebP 只 lossless 編碼） | v1 不編碼，無影響；未來「另存」會踩到 | 現在就記錄，未來另存需換 encoder |
| R11 | **SVG 動畫與字型 fallback** | 動畫 SVG 靜止；缺字型時文字空白 | v1 已限定靜態；UI 對「文字缺失」不特別處理 |

---

## 11. 未驗證／待補（誠實清單）

1. **沒有實測效能數字**。本文所有效能敘述都是機制性描述（reduced-IDCT、preview vs demosaic、SIMD 與否），不是 benchmark。若要寫進 spec 的效能目標，需另開量測票（用固定 fixture 集量 JPEG 4000×3000、AVIF 同尺寸、RAW develop）。
2. **`rawler` 對各機型的 preview 成功率未實測**；`SUPPORTED_CAMERAS.md` 是「能 decode raw」的清單，不等於「一定有 preview」。
3. **pdfium 對非嵌入 CJK 字型的渲染**未實測；MuPDF 有 bundled CJK 字型（有 primary source），pdfium 沒有對應宣告。
4. **`psd` 在「Maximize Compatibility 關閉」檔案上的行為**未實測（程式碼看不到明確偵測）。
5. **GStreamer `appsink` → 各 UI 框架 texture 的實際路徑**未驗證（取決於 UI 框架決策票）。
6. **libheif 1.23.7 與 `libheif-rs` 3.0.0 的 API 對應**只看了 README 的 feature 清單，未逐項核對 changelog。
7. **`image` 0.25.10 的 AVIF encoder 是否真的可用於「另存 AVIF」**未驗證（本票不需要）。
8. **poppler 的精確穩定版號**：我讀的是 master 的 `CMakeLists.txt`（`26.12.90`，屬開發版），未查 2026-12 當下的最新 stable release 公告。

---

## 12. 來源

**crates.io（版本／license／更新日）**
- <https://crates.io/crates/image>、<https://crates.io/crates/jxl-oxide>、<https://crates.io/crates/libheif-rs>、<https://crates.io/crates/rawler>、<https://crates.io/crates/rawloader>、<https://crates.io/crates/psd>、<https://crates.io/crates/resvg>、<https://crates.io/crates/pdfium-render>、<https://crates.io/crates/mupdf>、<https://crates.io/crates/ffmpeg-next>、<https://crates.io/crates/gstreamer>、<https://crates.io/crates/kamadak-exif>、<https://crates.io/crates/lcms2>、<https://crates.io/crates/moxcms>、<https://crates.io/crates/rav1d>、<https://crates.io/crates/jxl-encoder>

**`image` 與其 format crates**
- 格式表：<https://github.com/image-rs/image/blob/v0.25.10/src/lib.rs#L196-L213>
- Features：<https://github.com/image-rs/image/blob/v0.25.10/Cargo.toml>
- AVIF decoder（dav1d）：<https://github.com/image-rs/image/blob/v0.25.10/src/codecs/avif/decoder.rs>
- GIF compositing：<https://github.com/image-rs/image/blob/v0.25.10/src/codecs/gif.rs#L385-L424>
- ICO best_entry：<https://github.com/image-rs/image/blob/v0.25.10/src/codecs/ico/decoder.rs#L194-L210>
- `ImageDecoder` trait：<https://docs.rs/image/0.25.10/image/trait.ImageDecoder.html>
- `image-webp` 動畫 API：<https://github.com/image-rs/image-webp/blob/main/src/decoder.rs>
- `png`（APNG）：<https://github.com/image-rs/image-png/blob/master/README.md>
- `tiff`（支援矩陣）：<https://github.com/image-rs/image-tiff/blob/main/README.md>
- `zune-jpeg`：<https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg>

**現代格式**
- `jxl-oxide`：<https://github.com/tirr-c/jxl-oxide>、Cargo.toml <https://github.com/tirr-c/jxl-oxide/blob/main/crates/jxl-oxide/Cargo.toml>
- libheif：<https://github.com/strukturag/libheif>、COPYING <https://github.com/strukturag/libheif/blob/master/COPYING>、release <https://github.com/strukturag/libheif/releases/tag/v1.23.7>
- libde265：<https://github.com/strukturag/libde265/blob/master/COPYING>
- `libheif-rs`：<https://github.com/Cykooz/libheif-rs>
- libavif：<https://github.com/AOMediaCodec/libavif>
- dav1d：<https://code.videolan.org/videolan/dav1d/-/tags>
- `rav1d`：<https://github.com/memorysafety/rav1d>

**重量級格式**
- `rawloader` `RawImage`：<https://github.com/pedrocr/rawloader/blob/master/src/decoders/image.rs#L7-L43>
- `rawler` preview：<https://github.com/dnglab/dnglab/blob/main/rawler/src/analyze.rs#L228-L264>
- dnglab README／機型：<https://github.com/dnglab/dnglab>、<https://github.com/dnglab/dnglab/blob/main/SUPPORTED_CAMERAS.md>
- LibRaw 雙授權：<https://github.com/LibRaw/LibRaw/blob/master/COPYRIGHT>
- rawspeed license：<https://github.com/darktable-org/rawspeed/blob/develop/LICENSE>
- `psd` composite／flatten TODO／PSB：<https://github.com/chinedufn/psd/blob/master/src/lib.rs>
- resvg：<https://github.com/linebender/resvg#svg-support>、usvg features <https://github.com/linebender/resvg/blob/main/crates/usvg/Cargo.toml>
- pdfium LICENSE：<https://github.com/chromium/pdfium/blob/main/LICENSE>
- pdfium binaries：<https://github.com/bblanchon/pdfium-binaries/releases>
- `pdfium-render`：<https://github.com/ajrcarey/pdfium-render>
- MuPDF COPYING（AGPL）：<https://github.com/ArtifexSoftware/mupdf/blob/master/COPYING>
- `mupdf-rs`：<https://github.com/messense/mupdf-rs>
- poppler COPYING（GPL-2）：<https://gitlab.freedesktop.org/poppler/poppler/-/raw/master/COPYING>
- poppler 版本：<https://gitlab.freedesktop.org/poppler/poppler/-/raw/master/CMakeLists.txt>

**影片／音訊**
- FFmpeg LICENSE.md：<https://github.com/FFmpeg/FFmpeg/blob/master/LICENSE.md>
- FFmpeg 版本：<https://ffmpeg.org/download.html>、<https://ffmpeg.org/ffmpeg.html#Main-options>
- `ffmpeg-next`（maintenance mode）：<https://github.com/zmwangx/rust-ffmpeg>
- `gstreamer-rs`：<https://gitlab.freedesktop.org/gstreamer/gstreamer-rs>
- GStreamer seeking：<https://gstreamer.freedesktop.org/documentation/additional/design/seeking.html>
- `cpal`：<https://github.com/RustAudio/cpal>、`rodio`：<https://github.com/RustAudio/rodio>、`symphonia`：<https://github.com/pdeljanov/Symphonia>

**輔助**
- `kamadak-exif`：<https://github.com/kamadak/exif-rs/blob/master/src/lib.rs>
- `lcms2`：<https://github.com/kornelski/rust-lcms2>、Little CMS：<https://www.littlecms.com/>
- `moxcms`：<https://github.com/awxkee/moxcms>
