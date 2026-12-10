# AVIF 解碼路線（純 Rust 或系統 libavif）

> 對應 issue：[kotone-mygo/image-viewer#15](https://github.com/kotone-mygo/image-viewer/issues/15)（地圖 [#11](https://github.com/kotone-mygo/image-viewer/issues/11)）
> 調查日期：**2026-12-10**。版本／授權／MSRV 取自 crates.io registry API 當日查詢；API 與建置行為取自 crate tarball 內的原始碼；效能為本機實測。
> 方法：只用 primary sources（crates.io metadata、crate tarball 原始碼、上游 repo、libavif 的 `avif.h`、GitHub API）。凡屬工程判斷會標「工程判斷」。
> 實測環境：WSL2／Ubuntu 26.04、rustc 1.100.1、12 vCPU、7.6 GiB、無硬體 GPU、`-j 2`。probe crate 與 fixtures 在 `.worktrees/_scratch/research-avif/`（不進版控）。

---

## 0. TL;DR

1. **`avif-native` 不是 crate，是 `image` 0.25.10 的 feature**；而且 `image` 把它們拆成兩個：`avif`＝**編碼**（`ravif`／rav1e）、`avif-native`＝**解碼**（`dav1d` C＋`mp4parse`）。`default-formats` 含 `avif`（編碼）**不含** `avif-native` → `image` 的預設 feature **不能解碼 AVIF**。spec §4.2／§4.6 的寫法要改，但「這個 feature 不存在」與「`image` 沒 decode」都不對：decode 在，只是叫 `avif-native`。
2. **純 Rust 可行且更快**：`avif-decode` 3.0.0（BSD-3）→ `rav1d` 1.1.0（BSD-2）。24 MP 8-bit 解碼 **138–167 ms**、峰值 RSS **169 MiB**，比 spec 原路線（`image`＋`avif-native`→dav1d：192–210 ms、244 MiB）**快約 30%、記憶體少約 30%**。都遠低於 §4.5 的 1.5 s target。
3. **建置需要 `nasm`**：`rav1d` 的 `asm` feature 預設開，x86／x86_64 走 `nasm-rs`，沒有 nasm 時 build script **panic**（訊息見 §8）。本機原本沒有 nasm；我從 Ubuntu 的 `nasm_3.01` `.deb` 解到 scratch（無 sudo）驗證可建。aarch64 不需要 nasm（走 `cc` 編 `.S`）。
4. **`zenavif` 0.1.6 與 `rav1d-safe` 0.5.7 的授權是 `AGPL-3.0-only OR LicenseRef-Imazen-Commercial`**（crate 內附 `LICENSE-AGPL3`＋`LICENSE-COMMERCIAL`）。依 §4.6 政策與 map 的「不要 AGPL」立場 **直接排除**；它支援動畫與 ICC 也救不回來。
5. **系統路線（`libavif-sys` 0.18）在這台機器建不起來**：它用 `cmake` 從 source 編 libavif 1.4.2，**本機沒有 cmake**。而且它不是「系統 libavif」——libavif 與 dav1d 都是 source build（dav1d 走 meson／ninja／nasm）。
6. **spec 原路線（`image`＋`avif-native`）預設 build 直接失敗**：`dav1d-sys` 用 `system-deps` 找 `dav1d.pc`，找不到就報錯退出；要 `SYSTEM_DEPS_DAV1D_BUILD_INTERNAL=always` 才會 git clone dav1d 1.5.0 用 meson 編。這個環境變數 spec 沒寫，且需要 git／meson／ninja／nasm。
7. **irot／imir 四條路線都不套用**：`avif-decode`（`avif-parse` 根本不解析 `irot`）、`image`（`mp4parse` 有解析但 decoder 沒用）、`libavif`（解析進 `image->irot`，但 `avif.h` 明說「must be applied before rendering」）。實測 `abc_color_irot_alpha_irot.avif`（`ispe` 512×256、`irot`=1）兩條路線都回 512×256，**沒有轉 90°、沒有換寬高**。要嘛自己套，要嘛寫進 §4.7。
8. **EXIF orientation 反而免費**：`kamadak-exif` 0.6.2 支援 HEIF（含 AVIF），而 `src/decode/metadata.rs` 對所有格式都呼叫它。實測 `paris_icc_exif_xmp.avif` 讀到 60 個欄位、orientation=1。AVIF 的 Exif 轉正不需要 decoder 支援。
9. **ICC 只有 `avif-decode` 給不了**：`avif-parse` 完全不解析 `colr`；`image` 路線與 libavif 都有。v1.1 不轉 ICC，所以可接受，但要寫進 §4.7。
10. **建議：`avif-decode` 3.0.0（T1、feature `avif` 預設開）**，接受 nasm 當建置期工具，並把 §4.6 的政策句改成「需要**執行期**系統庫的 Decoder 預設關；`nasm` 是建置期工具、不算系統庫」。§4.2／§4.6／§4.7／§7.1 的逐條改法見本文第 11 節。

---

## 1. 先修正的事實：`avif-native` 是什麼

| 問題 | 事實（2026-12-10） | 來源 |
| --- | --- | --- |
| crates.io 上有 `avif-native` 這個 crate 嗎 | **沒有**。搜尋 crates.io 沒有此名稱的 crate | crates.io API `/crates/avif-native` → 404 |
| 那 spec 的「`image`＋`avif-native`」指什麼 | `image` 0.25.10 的 **Cargo feature** | [`image` v0.25.10 Cargo.toml](https://github.com/image-rs/image/blob/v0.25.10/Cargo.toml) |
| `image` 的 AVIF 到底能不能解碼 | **能**，但要 `avif-native`：`avif-native = ["dep:mp4parse", "dep:dav1d"]`（dav1d＝C 的 libdav1d） | 同上 |
| 那 `avif` feature 是幹嘛的 | **編碼**：`avif = ["dep:ravif", "dep:rgb"]`（ravif→rav1e）。它在 `default-formats` 裡，所以 `image` 的預設 feature 拉進編碼器、卻**不能解碼** | 同上 |

本專案 `Cargo.toml` 已經是 `default-features = false` ＋明列格式，所以現況不會被 `avif`（編碼）污染；但 v1.1 若要解碼，**不能只加 `avif`**，必須加 `avif-native`（＝C 依賴），或改用本票建議的純 Rust crate。

`image` 的 AVIF decoder 實作細節（`src/codecs/avif/decoder.rs`）：

- 建構子就解完 primary 與 alpha（`send_data`＋`read_until_ready`），所以 **尺寸要等解完才知道**（[L84–L120](https://github.com/image-rs/image/blob/v0.25.10/src/codecs/avif/decoder.rs#L84-L120)）。
- 8／10／12-bit 都收，`color_type()` 回 `Rgba8`／`Rgba16`（L329–L340）。
- `icc_profile()` 有實作，來源是 `mp4parse::icc_colour_information()`（L97–L101、L342–L344）。
- 沒有任何 irot／imir 或動畫程式碼。

---

## 2. 版本快照（2026-12-10）

### 2.1 Rust crates

| Crate | 最新版 | 發布日 | License | MSRV | 上游 | 維護狀態 |
| --- | --- | --- | --- | --- | --- | --- |
| `avif-decode` | **3.0.0** | 2026-09-20 | **BSD-3-Clause** | 1.98 | [kornelski/avif-decode](https://github.com/kornelski/avif-decode) | 20★、2 open issue、最後 commit 2026-09-20、badge `passively-maintained`、累計 94,946 下載 |
| `rav1d` | **1.1.0** | **2025-05-07** | **BSD-2-Clause** | 1.79 | [memorysafety/rav1d](https://github.com/memorysafety/rav1d) | 655★、126 open issue、最後 commit 2026-10-27（**19 個月沒有 release**） |
| `avif-parse` | 2.1.0 | 2026-03-27 | **MPL-2.0** | 1.90 | [kornelski/avif-parse](https://github.com/kornelski/avif-parse) | 穩定，`avif-decode` 的容器層 |
| `image` | 0.25.10 | 2026-03-10 | MIT OR Apache-2.0 | 1.88 | [image-rs/image](https://github.com/image-rs/image) | 見上 |
| `dav1d`（-rs） | 0.11.1→app 會用；0.12.1 最新 | 2025-11-25／2026-11-28 | MIT | 1.78／1.85 | [rust-av/dav1d-rs](https://github.com/rust-av/dav1d-rs) | 63★、最後 commit 2026-11-28 |
| `dav1d-sys` | 0.8.3（app 會用）／0.9.1 | 2025-05-28／2026-11-28 | MIT | — | 同上 | 用 `system-deps`：pkg-config 或 source build |
| `libavif-sys` | **0.18.0+libavif.1.4.2** | 2026-11-13 | BSD-2-Clause | 1.63 | [njaard/libavif-rs](https://github.com/njaard/libavif-rs) | 83★、最後 commit 2026-11-16 |
| `libavif`（safe wrapper） | 0.15.0 | 2026-11-13 | BSD-2-Clause | 1.88 | 同上 | 只有 `width()`／`height()`，不吐 ICC／irot |
| `libdav1d-sys` | 0.8.0+libdav1d.1.5.4 | 2026-11-13 | BSD-2-Clause | — | 同上 | meson＋ninja 從 source 編 |
| `zenavif` | 0.1.6（**0.1.7 已 yanked**） | 2026-04-27 | **AGPL-3.0-only OR LicenseRef-Imazen-Commercial** | 1.93 | [imazen/zenavif](https://github.com/imazen/zenavif) | 6★、19 open issue、最後 commit 2026-12-09 |
| `rav1d-safe` | 0.5.7（zenavif 0.1.6 用）／0.7.0 | 2026-05-26／2026-12-09 | **同上** | 1.89 | [imazen/rav1d-safe](https://github.com/imazen/rav1d-safe) | 11★ |

### 2.2 Native libraries

| Library | 版本 | License | 來源 |
| --- | --- | --- | --- |
| libavif | **1.4.2**（vendored 在 `libavif-sys` 0.18 內，cmake build） | BSD-2-Clause（類） | crate 內 `libavif/include/avif/avif.h`：`AVIF_VERSION_MAJOR 1 / MINOR 4 / PATCH 2` |
| dav1d | 上游最新 tag **1.5.5**；但 `libdav1d-sys` 0.8 內建 **1.5.4**、`dav1d-sys` 0.8.3 clone **1.5.0** | BSD-2-Clause | `code.videolan.org` tags／各 crate 的 build script |

---

## 3. 路線 A：`avif-decode` 3.0.0（`rav1d` 純 Rust）

### 3.1 API（實際簽名，`src/lib.rs`）

```rust
pub fn Decoder::from_avif(&[u8]) -> Result<Decoder>       // 記憶體內
pub fn Decoder::from_reader<R: io::Read + ?Sized>(&mut R) -> Result<Decoder>
pub fn Decoder::to_image(self) -> Result<Image>

pub enum Image {
    Rgb8(ImgVec<Rgb<u8>>),   Rgb16(ImgVec<Rgb<u16>>),
    Rgba8(ImgVec<Rgba<u8>>), Rgba16(ImgVec<Rgba<u16>>),
    Gray8(ImgVec<Gray<u8>>), Gray16(ImgVec<Gray<u16>>),
}

pub enum Error { Io, Rav1d(u32), Avif(avif_parse::Error), Yuv(..), Unsupported(&'static str), InternalError(&'static str) }
```

- 執行緒數不可設定：`available_parallelism().min(32)`（L66–L83）。在這台 12 vCPU 就是 12 條 rav1d 執行緒。
- 沒有「只解析不解碼」的 API，**也拿不到尺寸**——要看尺寸得自己再加 `avif-parse`（見本文 11.4）。
- 輸出是 `imgref::ImgVec`，`rgb` crate 的 `Rgb`／`Rgba`／`Gray`；本專案要轉成 `rgba8`（見本文 11.4）。

### 3.2 能力（README ＋ 原始碼 ＋ 實測）

| 能力 | 結果 | 證據 |
| --- | --- | --- |
| still 解碼 | ✅ | `from_avif`＋`to_image` |
| alpha | ✅ 8-bit／16-bit，premultiplied 與 uncorrelated 都處理（自動反乘） | `image.rs` `write_alpha8/16`、`unpremultiply8/16`；實測 pixel-sum 與 dav1d 完全相同（本文 9.3） |
| 10／12-bit | ✅ 回 `Rgb16`／`Rgba16`（10-bit 樣本、12-bit 樣本都驗過） | 實測 `fox.profile{1,2}.*bpc` |
| 單色 | ✅ `Gray8`／`Gray16` | `Planes::Mono8/Mono16` |
| 4:2:0／4:2:2／4:4:4 | ✅（box upsampling；README 提醒 AVIF 沒規定 upsampling 演算法） | README |
| film grain | ✅（rav1d 做 AV1 film grain synthesis） | README |
| animation（`avis`） | ❌ **明確錯誤**：`Avif(Unsupported("Animated AVIF is not supported. Please use real AV1 videos instead."))` | `avif-parse` `src/lib.rs` L752–753：`ftyp.major_brand == b"avis"` 直接 `Unsupported`；實測兩個動畫 fixture 都回這個訊息 |
| ICC | ❌ **完全沒有**：`avif-parse` 不解析 `colr`，`Image` 也沒有欄位 | grep `avif-parse` 無 `colr`／`icc`；實測 `paris_icc_exif_xmp.avif` 解得出來但沒有 ICC 可拿 |
| irot／imir | ❌ **不解析、不套用**：`avif-parse` 沒有 `irot`／`imir` 程式碼 | grep；實測 `abc_color_irot_alpha_irot.avif` 回 512×256（`ispe` 也是 512×256，`irot`=1） |
| HDR／gain map | ❌ README 明寫 unsupported（`clli`／`mdcv` 有解析到但不用） | README、`AvifData` 欄位 |
| `clap` 裁切 | ❌ README：「lossless cropping is a dangerous footgun」 | README |

### 3.3 錯誤行為（實測，無 panic）

| 輸入 | 回傳 |
| --- | --- |
| 截半的 AVIF | `Avif(InvalidData("unread box content or bad parser sync"))` |
| 空檔案 | `Avif(InvalidData("missing meta"))` |
| 隨機 bytes | `Avif(InvalidData("'ftyp' box must occur first"))` |
| 動畫 AVIF | `Avif(Unsupported("Animated AVIF is not supported…"))` |

→ 這些都很好映射：`InvalidData`／`UnexpectedEOF`→`Corrupt`，`Unsupported`→`Unsupported`，`Rav1d`→`Corrupt`，`Io(OutOfMemory)`→`ResourceLimit`。

---

## 4. 路線 B：`zenavif` 0.1.6（`rav1d-safe`）——授權排除

- **授權是阻斷點**：`license = "AGPL-3.0-only OR LicenseRef-Imazen-Commercial"`，tarball 內是 `LICENSE-AGPL3` ＋ `LICENSE-COMMERCIAL`（Imazen 商業授權）。`rav1d-safe` 0.5.7 相同。它 fork 自 BSD-2 的 rav1d，但 Imazen 把**自己的衍生版本**改成 AGPL／商業雙授權。
- GitHub repo 的 license 欄位顯示 BSD-2-Clause，與 crate metadata 不一致 → **授權不明確**，這種東西放進 §4.6 的依賴表本身就是風險。
- 功能其實最完整：`decode()`→`PixelBuffer`、`decode_animation()`→`DecodedAnimation`、`ImageInfo` 有 `bit_depth`／`rotation`／`mirror`（`irot`／`imir` 有解析、**只回報不套用**）、`DecoderConfig`（threads／grain／frame_size_limit）、ICC 走 `zencodec` 的 policy。
- 維護：0.1.7（2026-05-02）**已被 yank**、6★、19 open issue、只有 Imazen 一家。
- **工程判斷**：即使接受 AGPL，也不值得為了一個格式把整個 app 的授權選項歸零（沿用研究 #3 的 §2 立場）。排除。

---

## 5. 路線 C：`libavif-sys` 0.18 ＋ libavif／libdav1d

- **它建的是 source，不是系統 libavif**：`build.rs` 用 `cmake` crate 編 crate 內 vendored 的 libavif 1.4.2，`-DAVIF_LIBYUV=OFF`，codec 用 `AVIF_CODEC_DAV1D=SYSTEM`，而那個「SYSTEM」dav1d 來自 `libdav1d-sys`——後者用 **meson＋ninja** 從 source 編 dav1d 1.5.4（`build.rs` 直接 `Command::new("meson")`）。
- **本機不可建**：`which cmake` 沒有；`libavif-sys` 的 README 明寫「cmake is required for compiling the crate」。`pkg-config --exists libavif`／`dav1d` 都是 no。
- **功能**（`avif.h` 1.4.2）：`image->icc`、`image->depth`、alpha plane、`image->irot`／`imir`＋`transformFlags`、序列可用 `avifDecoderNextImage()` 逐格、`ignoreExif`／`ignoreXMP` 開關。**但 irot／imir 要呼叫端自己套**（`avif.h` L1330：「the transform must be applied before rendering or converting the image」）。
- safe wrapper `libavif` 0.15 只暴露 `width()`／`height()`，沒有 ICC／depth／irot 存取器（`decode_rgb` 只給 8-bit）→ 要走這條就得直接寫 `libavif-sys` 的 unsafe，或自己再包一層。
- **工程判斷**：為了 AVIF 引入 cmake＋meson＋ninja＋nasm 四個建置工具、一層 unsafe FFI，換到的只有「ICC 與容器 metadata 比較完整」，而 v1.1 不轉 ICC。不划算。

---

## 6. 路線 D：`image` 0.25.10 ＋ `avif-native`（spec 原路線）

- **預設 build 失敗**（實測）：`dav1d-sys v0.8.3` build script 用 `system-deps` 找 `dav1d.pc`，找不到就：

  ```
  The system library `dav1d` required by crate `dav1d-sys` was not found.
  The file `dav1d.pc` needs to be installed …
  ```
- 要 `SYSTEM_DEPS_DAV1D_BUILD_INTERNAL=always` 才會走 `build::build_from_src`：`git clone --depth 1 -b 1.5.0 https://code.videolan.org/videolan/dav1d.git` ＋ `meson setup -Ddefault_library=static` ＋ `ninja install`。**建置期要網路、git、meson、ninja，以及 dav1d 的 asm 要 nasm。**
- 功能：ICC ✅（實測 `paris_icc_exif_xmp.avif` 讀到 596 B）、alpha ✅、8／10／12-bit ✅（`Rgba8`／`Rgba16`）、動畫 ❌（回泛用的 `Decoding(… InvalidArgument)`，訊息品質差）、irot／imir ❌（`mp4parse` 有 `ItemProperty::Rotation/Mirroring`，decoder 沒用）。
- 尺寸要等解完才知道（建構子就解碼），**沒辦法在解碼前做 375 MP 的 `ResourceLimit` 判斷**。

---

## 7. 能力對照表

| 能力 | `avif-decode` 3.0.0 | `image`＋`avif-native` | `libavif-sys` 0.18 | `zenavif` 0.1.6 |
| --- | --- | --- | --- | --- |
| still 解碼 | ✅ | ✅ | ✅ | ✅ |
| alpha（含 premultiplied） | ✅ | ✅ | ✅ | ✅ |
| ICC | ❌ | ✅ | ✅（`image->icc`） | ✅ |
| irot／imir 套用 | ❌ 不解析 | ❌ 不套用 | ❌ 解析但不套用 | ❌ 解析但不套用 |
| 10／12-bit | ✅ `Rgb16`／`Rgba16` | ✅ `Rgba16` | ✅ | ✅ |
| 單色 | ✅ `Gray8/16` | ✅（轉 RGBA） | ✅ | ✅ |
| animation | ❌ 明確 `Unsupported` | ❌ 泛用錯誤 | ✅ 逐格 API | ✅ `decode_animation` |
| EXIF orientation | ➖ 由 `kamadak-exif` 另外讀（可行） | ➖ 同上 | ➖ 同上 | ➖ 同上 |
| 尺寸免解碼取得 | ❌（要另加 `avif-parse`） | ❌ | ✅（`avifDecoderParse`） | ✅ |
| 授權 | BSD-3／BSD-2／MPL-2.0 | MIT／Apache＋MIT（binding） | BSD-2 全鏈 | **AGPL／商業** |
| 本機可建 | ✅（需 nasm） | ✅（需環境變數＋git／meson／ninja／nasm） | ❌ **缺 cmake** | ✅（但授權不行） |

---

## 8. 建置需求與成本（實測）

| 路線 | clean release build（`-j 2`） | 建置期工具 | runtime `.so` |
| --- | --- | --- | --- |
| `avif-decode` 3.0.0 | **2m19s** | `nasm` ≥ 2.14（x86／x86_64；aarch64 走 `cc`） | 無 |
| `image`＋`avif-native` | **1m54s**（含 dav1d C） | `SYSTEM_DEPS_DAV1D_BUILD_INTERNAL=always`＋git＋meson＋ninja＋nasm | 無（靜態） |
| `libavif-sys` 0.18 | **不可建**（缺 cmake） | cmake＋meson＋ninja＋nasm | 無（靜態） |

`rav1d` 沒有 nasm 時的失敗訊息（`build.rs` 直接 panic，不是警告）：

```
NASM build failed. Make sure you have nasm installed or disable the "asm" feature.
You can get NASM from https://nasm.us or your system's package manager.
```

- 本機原本沒有 nasm；我用 `apt-get download nasm`（Ubuntu 26.04 的 **nasm 3.01**）解到 scratch 再加 `PATH` 就建起來了——**不需要 sudo**，一顆 530 kB 的 deb。
- **`avif-decode` 無法從依賴端關掉 rav1d 的 `asm`**：它對 x86／x86_64 宣告 `rav1d` 的**預設 features**（含 `asm`），Cargo 的 feature 聯集會讓下游關不掉。要關只能改 rav1d（`[patch]`／vendored fork）或不用 `avif-decode` 直接接 `rav1d`＋`avif-parse`。**工程判斷**：預設接受 nasm，比維護 fork 便宜。
- Windows 交叉建置（ADR-0005）：`nasm-rs` 會依 target OS 自己選 `-fwin64`（`nasm-rs` `src/lib.rs` L27）。**實測 `cargo build --release --target x86_64-pc-windows-gnu` 成功**（1m57s，產出 8.9 MB 的 `.exe`，nasm→COFF→mingw 連結沒問題），但**建置主機仍需 nasm**。

### 二進位大小

| 量測 | 大小 |
| --- | --- |
| `hello`（同 profile、strip） | 337,200 B |
| `avif-decode` 解碼 probe（strip） | 3,584,224 B |
| **增量** | **≈ +3.1 MiB**（未 strip 時 4,817,816 B，增量 ≈ +4.4 MiB） |

（probe 用 `default-features = false`，沒有 `lodepng`／CLI。）

---

## 9. 效能與記憶體（實測）

fixture：`ravif 0.13`（rav1e）產生的 6000×4000、q=60、speed=10、**4:4:4** AVIF（8-bit 1.53 MB、10-bit 2.24 MB）。4:4:4 比真實世界的 4:2:0 慢，**這些數字偏保守**。

### 9.1 24 MP 解碼

| 路線 | 8-bit first／warm | 8-bit 峰值 RSS | 10-bit first／warm | 10-bit 峰值 RSS | 輸出型別 |
| --- | --- | --- | --- | --- | --- |
| `avif-decode`（rav1d 1.1.0，asm on） | **128–155 ms／138–167 ms** | **169 MiB** | 161–221 ms／161–212 ms | **318 MiB** | `Rgb8`／`Rgb16` |
| `image`＋`avif-native`（dav1d 1.5.0） | 192–210 ms | 244 MiB | 379–394 ms | 457 MiB | `Rgba8`／`Rgba16` |

- 1.19 MP 10-bit（`fox.profile2.10bpc.yuv422.avif`）：`avif-decode` 13.8 ms／19 MiB；`image` 18.9–23.2 ms／41 MiB。
- 對照 §4.5 v1.1 target「AVIF 24 MP 首屏 ≤1.5 s」：**兩條都輕鬆達標**，純 Rust 約 target 的 1/10。
- 4:4:4 且 10-bit 是最重的情境；實務 4:2:0 8-bit 會更快（未實測）。
- 機器負載會影響數字（同時有其他 agent 在建置時看過 200 ms＋），上表取多次執行的最小值。

### 9.2 記憶體結構

`avif-decode` 的峰值 ≈ 輸出緩衝（8-bit RGB 72 MB／10-bit RGB 144 MB）＋ rav1d 的 frame buffer（約 1.5 bytes/px × 幾個 plane）＋ 輸入檔。所以 **10-bit 24 MP 的 318 MiB 裡有一半是 `Rgb16` 輸出**；若在 adapter 裡直接降到 `rgba8` 可以省掉（代價是轉換時要多一份暫存）。

### 9.3 正確性交叉驗證

同一份 `abc_color_irot_alpha_irot.avif`（含 alpha）兩條路線解出的像素 checksum **完全相同**：

```
avif-decode (rav1d) : pixel-sum=472382385  n=131072  alpha-sum=17751746
image (dav1d)       : pixel-sum=472382385  n=131072  alpha-sum=17751746
```

→ rav1d 的 alpha／premultiplied 處理與 dav1d 一致，沒有便宜行事。

---

## 10. 授權與維護

- **可用組合（全部寬鬆）**：`avif-decode` BSD-3 ／ `rav1d` BSD-2 ／ `avif-parse` MPL-2.0（檔案級 copyleft，靜態連結 OK，要在 `docs/` 標注）／`rgb`、`yuv`、`imgref`、`bytemuck`、`log`、`quick-error` 皆 MIT／Apache／BSD 類。與 §4.6 的「v1 授權是 MIT／Apache／BSD／CC0／OFL」**相容**。
- **不可用**：`zenavif`／`rav1d-safe`（AGPL-3.0-only OR Imazen Commercial）。
- **維護風險（誠實）**：
  - `rav1d` 1.1.0 停在 2025-05-07，**19 個月沒有 release**，126 個 open issue。它是 Prossimo／memorysafety 的專案、commit 還在動（2026-10-27），但「有沒有新版」不由我們決定。
  - `avif-decode` 只有 20★、2 open issue、最後 commit 2026-09-20。**但它只有 1,077 行**（含 CLI），真的出事 vendored 進 repo 的成本很低。
  - `image` 路線的 `dav1d-sys` 在找不到系統庫時要 build 期 git clone（供應鏈風險：build 時從 code.videolan.org 抓 code）。
- **工程判斷**：把「解碼正確性」壓在 rav1d（一個 port of dav1d、有交叉驗證過的 655★ 專案）上，把「容器解析」壓在 `avif-parse`（kornelski，MPL-2.0，`image` 以外最常用的 AVIF parser）上，風險分佈比壓在單一 AGPL 廠商或 cmake 全鏈上好。

---

## 11. 建議（給 D1 的可貼參數）

### 11.1 路線

**`avif-decode` 3.0.0（`default-features = false`）＋ `rav1d` 1.1.0（BSD-2）＋直接依賴 `avif-parse` 2.1.0。**
Tier **T1**（純 Rust、feature gate），feature 名稱 **`avif`**，**預設開**。

理由：唯一「純 Rust＋本機可建＋授權乾淨＋比 C 路線快」的組合；bin 增量 3.1 MiB；24 MP 138–167 ms。

```toml
[features]
default = ["avif"]
avif = ["dep:avif-decode", "dep:avif-parse"]

[dependencies]
avif-decode = { version = "=3.0.0", default-features = false, optional = true }
avif-parse = { version = "2.1", optional = true }   # 只為了「解碼前拿尺寸」；與 avif-decode 內部同版本
```

**替代方案（若 D1 認為「預設 build 只靠 Cargo」不可破）**：`avif` 預設關，Tier 仍是 T1，release build 用 `--features avif`。代價是預設 binary 看不到 AVIF，v1.1 的「AVIF 可看」只在 release build 成立。**工程判斷**：不建議——nasm 只在建置期、沒有執行期風險，而 `--no-default-features` 已經是逃生門。

### 11.2 §4.2 表格列（取代現有 AVIF 那列）

```markdown
| 現代 | AVIF（`avif-decode` 3.0.0 → `rav1d` 1.1.0） | T1 | BSD-3-Clause＋BSD-2-Clause＋MPL-2.0 | 內建（feature `avif`，預設開） | — | ● 可看 | — | 動畫 AVIF → `Unsupported`；irot／imir 不套用；ICC 不讀取（維持 sRGB 假設） | R20 |
```

### 11.3 §4.6 要改的三處

1. 直接依賴表增兩列：

```markdown
| `avif-decode` 3.0.0（`default-features = false`） | AVIF 解碼（rav1d，純 Rust） | T1 |
| `avif-parse` 2.1.0 | AVIF 容器 metadata（尺寸／位深，解碼前的 guard） | T1 |
```

2. 系統依賴表**刪掉 `dav1d` 那一列**（AVIF 不再需要系統 libdav1d；HEIC 的 libheif 保留）。

3. 政策句改寫（原本「需要 C／系統庫的 Decoder（AVIF／HEIC／影片）是 feature、預設關」）：

```markdown
- 需要**執行期** C／系統庫的 Decoder（HEIC／影片）是 Cargo feature、**預設關**。
- 純 Rust 的 T1 feature（`psd`／`raw`／`avif`）**預設開**。
- T1 的**建置期**工具不算系統庫：`avif` 在 x86／x86_64 需要 `nasm` ≥ 2.14（`rav1d` 的 asm；aarch64 用 `cc`）。
  沒有 nasm 時 `cargo build` 會失敗（訊息 `NASM build failed…`）；`--no-default-features` 可繞過，AVIF 變成 `Unavailable`。
  建置環境（含 Windows 交叉建置）都要有 nasm；`docs/agents/environment.md` 要記這條。
```

### 11.4 轉換層（adapter）要注意的四件事

1. **像素正規化**：`Frame.rgba8` 是 8-bit RGBA（§3.2 invariant 10），所以 `Rgb8→RGBA8(α=255)`、`Rgb16/Rgba16`（10／12-bit）要降到 8-bit、`Gray8/Gray16` 展開成 RGBA。不要讓 16-bit 進到現有管線。
2. **尺寸 guard**：`avif-decode` 沒有「只解析」API。要先用 `avif-parse` 的 `AvifData::from_reader`＋`primary_item_metadata()` 拿 `max_frame_width`／`max_frame_height`／`bit_depth`／`monochrome`，套 §4.5 的 375 MP `ResourceLimit`，再交給 `avif-decode`（它會再 parse 一次，成本 ~1 ms，可接受）。
3. **ICC／orientation**：`icc_profile` 一律 `None`；orientation 走既有的 `read_metadata()`（`kamadak-exif` 已支援 HEIF／AVIF，實測可讀 `paris_icc_exif_xmp.avif` 的 60 個 Exif 欄位）。
4. **irot／imir**：不套用。若日後要修，`avif-parse` 沒有這個資訊，得自己讀 `ipco` 的 `irot`／`imir` → 對映到現有 `Orientation`：`irot` 的 `angle` 以**逆時針** 90° 為單位，`angle=1` → `Orientation::Rotate270`（EXIF 8）、`angle=3` → `Orientation::Rotate90`（EXIF 6）；`imir` 的 `axis` 0／1 ↔ `FlipV`／`FlipH`。90°／270° 要交換寬高。

### 11.5 §4.7 的 AVIF 條目（取代現有「AVIF：動畫不支援」一行）

```markdown
- AVIF：動畫（`avis` brand）→ `Unsupported`＋「動畫 AVIF 不支援」提示（`avif-parse` 直接擋，訊息明確）。
  irot／imir 不套用（含 90° 旋轉的檔案會顯示為未旋轉、寬高不交換）；ICC 不讀取（只假設 sRGB）；
  `clap` 裁切不支援；HDR／gain map 不支援。EXIF orientation 照 v1 的 `kamadak-exif` 路徑走。
```

### 11.6 §7.1 風險表增一列（R4 已在 v1 失效，不重編號）

```markdown
| R20 | `rav1d` 的 asm 需要 nasm；`rav1d` 1.1.0 已 19 個月沒有 release | v1.1 | 建置期硬需求並文件化；`avif` 可 `--no-default-features` 關閉；`rav1d`／`avif-decode` 精確釘版（`=1.1.0`／`=3.0.0`） | T1＋建置腳本檢查 |
```

### 11.7 §4.5 不需要改

實測 24 MP 138–167 ms，遠低於 1.5 s。**工程判斷**：把「AVIF 24 MP」加進 `xtask bench` 的 fixture 集即可（同一份 6000×4000、8-bit 4:4:4）。

---

## 12. 未驗證／待補（誠實清單）

1. **4:2:0／4:2:2 的 24 MP 沒實測**（fixture 是 4:4:4，屬最重情境）；真實照片的熵也不同，數字偏保守但不保證。
2. **關掉 rav1d `asm` 的效能代價沒量**（`avif-decode` 無法從依賴端關，要 fork 或直接用 rav1d）。若 D1 不想引入 nasm，這是必須先量的東西。
3. **大尺寸 guard 只用 `avif-parse` 的 metadata 推論**，沒有真的拿 375 MP 的 AVIF 去撞 `ResourceLimit`（機器只有 7.6 GiB，會 OOM 其他 agent）。
4. **WSL 的 `rav1d` 多執行緒行為**只在 12 vCPU 上測過；`available_parallelism().min(32)` 在 32 核機器上會開 32 條，未測。
5. **Windows 交叉建置**只驗到「probe 的 `--target x86_64-pc-windows-gnu` 建置成功」，沒有在 Windows 上實跑，也沒跑 `cargo xtask windows`（那要改 main checkout）。
6. **`avif-parse` 的 MPL-2.0 標注**要進 `docs/` 的授權清單（本票只確認可行，沒動授權文件）。
7. **ICC 檔案走純 Rust 路線的色偏程度**沒量（沒有 4K 廣色域 AVIF fixture）。

---

## 13. 來源

**crates.io（版本／授權／MSRV／依賴）**
- <https://crates.io/crates/avif-decode>、<https://crates.io/crates/zenavif>、<https://crates.io/crates/rav1d>、<https://crates.io/crates/rav1d-safe>、<https://crates.io/crates/avif-parse>、<https://crates.io/crates/image>、<https://crates.io/crates/dav1d>、<https://crates.io/crates/dav1d-sys>、<https://crates.io/crates/libavif-sys>、<https://crates.io/crates/libavif>、<https://crates.io/crates/libdav1d-sys>、<https://crates.io/crates/system-deps>
- 依賴圖：`/api/v1/crates/<name>/<version>/dependencies`

**`avif-decode` 3.0.0（tarball 原始碼）**
- API：`src/lib.rs`（`Decoder::from_avif`／`from_reader`／`to_image`、`Image`、`Error`）
- alpha／16-bit：`src/image.rs`（`write_alpha8/16`、`unpremultiply8/16`）
- README（能力與 unsupported 清單）：<https://github.com/kornelski/avif-decode>
- 上游：<https://github.com/kornelski/avif-decode>

**`avif-parse` 2.1.0（tarball 原始碼）**
- 動畫擋法：`src/lib.rs` L752–753（`major_brand == b"avis"` → `Unsupported("Animated AVIF is not supported…")`）
- `AvifData` 欄位（無 ICC／無 irot）：`src/lib.rs` L286–L319
- `AV1Metadata`（`max_frame_width/height`、`bit_depth`、`monochrome`）：`src/lib.rs` L321–L352

**`rav1d` 1.1.0（tarball 原始碼）**
- `Cargo.toml`：`default = ["asm", "asm_arm64_dotprod", …]`、`bitdepth_8/16`
- `build.rs`：`nasm.min_version(2, 14, 0)`、`use_nasm = match arch { X86 => true, Arm => false }`、panic 訊息
- README：<https://github.com/memorysafety/rav1d>（「For x86 targets, you'll also need to install nasm」）

**`image` 0.25.10（tarball 原始碼）**
- features：`avif = ["dep:ravif","dep:rgb"]`、`avif-native = ["dep:mp4parse","dep:dav1d"]`、`default-formats` 含 `avif`
- decoder：`src/codecs/avif/decoder.rs`（ICC L97–L101／L342、bit depth L101–L113、`color_type` L334–L339、無 irot／無動畫）
- 原始碼：<https://github.com/image-rs/image/blob/v0.25.10/src/codecs/avif/decoder.rs>

**`libavif-sys` 0.18 ＋ libavif 1.4.2（tarball 原始碼）**
- `build.rs`（`cmake::Config`、`AVIF_CODEC_DAV1D=SYSTEM`、`AVIF_LIBYUV=OFF`）
- `libavif/include/avif/avif.h`：`AVIF_VERSION 1.4.2`、`avifImageRotation`／`avifImageMirror`、L1330（「transform must be applied before rendering」）、`AVIF_IMAGE_CONTENT_SAMPLE_TRANSFORMS`
- README：「cmake is required for compiling the crate」、「dav1d requires ninja/meson and nasm」
- 上游：<https://github.com/njaard/libavif-rs>

**`dav1d-sys` 0.8.3／`dav1d` 0.11.1（tarball 原始碼）**
- `build.rs`：`system_deps::Config::new().add_build_internal("dav1d", build::build_from_src).probe()`；`build_from_src` 會 `git clone -b 1.5.0 https://code.videolan.org/videolan/dav1d.git` ＋ `meson setup` ＋ `ninja`
- `dav1d` Cargo.toml：`dav1d-sys ^0.8.2`

**`nasm-rs` 0.3.2**
- `src/lib.rs` L27：`"windows" | "uefi" => ("-fwin64", "-g")` → 交叉建置不必自己傳 `-fwin64`

**`kamadak-exif` 0.6.2**
- `src/isobmff.rs`：`HEIF_BRANDS = [mif1, msf1]`、`read_from_container` 走 HEIF
- `src/doc.rs`：「Support for parsing Exif in HEIF (HEIC/AVIF) has been added.」

**GitHub API（維護狀態）**
- <https://api.github.com/repos/kornelski/avif-decode>、`/imazen/zenavif`、`/memorysafety/rav1d`、`/njaard/libavif-rs`、`/rust-av/dav1d-rs`、`/imazen/rav1d-safe`

**fixtures**
- 10／12-bit、動畫、ICC：libavif 的 `tests/data`（`fox.profile*.avif`、`Chimera-AV1-10bit-480x270.avif`、`alpha_video.avif`、`paris_icc_exif_xmp.avif`、`abc_color_irot_alpha_irot.avif`）
- 24 MP：本機用 `ravif 0.13`（rav1e）產生，參數 q=60／speed=10／4:4:4／8-bit 與 10-bit
