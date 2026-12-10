# 多頁 TIFF 的讀取：`tiff` 0.11.3 的換頁 API、成本與限制

> 對應 issue：[kotone-mygo/image-viewer#19](https://github.com/kotone-mygo/image-viewer/issues/19)（地圖 [#11](https://github.com/kotone-mygo/image-viewer/issues/11)「Rust 影像檢視器 v1.1 規格」）
> 調查日期：**2026-12-10**。版本號取自 crates.io API 當日回應；API 行為取自 `tiff` 0.11.3 的 `.crate` 原始碼（`CARGO_HOME` 內已解開）與 docs.rs 0.11.3，非憑記憶。
> 方法：primary sources（crates.io registry API、docs.rs、上游 crate 原始碼、v1 的 `src/decode/tiff.rs` 與 spec）＋在本機用 0.11.3 建小型 fixture 實測。凡屬工程判斷而非查證事實，會標「工程判斷」。計時是 WSL2 上 release build 的數量級，不是 release 數字（`docs/agents/environment.md`）。
> 實測程式與 fixture：`.worktrees/_scratch/research-tiff/`（`probe/`、`fixtures/`、`out/`；不進版控）。重現方式見第 13 節。

---

## 0. TL;DR

1. **沒有「頁數」API**：`tiff` 0.11.3 沒有 `num_images()`／`image_count()`。頁數只能走 IFD 鏈（`more_images()`＋`next_image()`）。**100 頁 = 0.3–0.6 ms**（每頁 2.5–6.5 µs，依 strip 數與頁快取冷熱；WSL2 抖動 2 倍以上），**完全不解碼像素**，成本可忽略。
2. **隨機存取有現成 API**：`Decoder::seek_to_image(n)`。訪問過的頁是 O(1)（3 µs 上下，單次 IFD 讀）；沒訪問過就往後走（第 99 頁 184 µs）。超出範圍回 `FormatError(ImageFileDirectoryNotFound)`。**沒有** seek-by-offset。
3. **每頁的 dimensions／Orientation／ICC／photometric／compression 都可以不同**，API 全部按「當前頁」回答。但 crate **不實作 TIFF 6.0 的「缺 tag 沿用上一頁」繼承規則**，每頁缺的 tag 一律重置為預設值（`image.rs:164-165` 原始碼註解）。
4. **photometric 不是「每頁都一樣回 `Unsupported`」**：RGB+alpha → `RGBA`（v1 現在會**接受**）、gray+alpha → `Multiband`（`Unsupported`）、YCbCr subsampling (1,1) → `read_image` **成功**並回非 RGB 位元組（只能靠 `colortype()` 拒絕）、CIELab → `colortype()` 就 `Err`（v1 現在**誤報 `Corrupt`**）、IccLab → `Lab`（`Unsupported`）。
5. **只解當前頁**：`read_image()` 每次配一個 `w×h×samples` buffer，decoder 本身不保留像素。A4 300 dpi（8.7 MP）一頁 4.5–7.6 ms（uncompressed）、10.3 ms（deflate）；峰值 RSS 28 MB；100 頁的檔案換頁成本與 2 頁相同。→ **TIFF 不需要 page cache、也不需要 prefetch**（與 PDF 相反）。
6. **契約**：`frame_count`＝頁數、`multi_page = frame_count > 1`、`animation = false`、`delays` 空、`size`／`orientation`／`icc_profile` 取第 1 頁。**但 v1 的 engine 有一條 `frame.size() == meta.size` 不變量**（`src/app/engine.rs:911`），頁與頁尺寸不同會被判 `Corrupt("animation frame size changed")` → §3.2 要選 A（限制同尺寸）或 B（`FrameReady` 帶 `size`）；PDF 也有同樣問題，建議 B。
7. **編輯**：多頁 TIFF 唯讀（`editable = false`），單頁 TIFF 維持可編輯。現有 UI 守門 `editable && frame_count == 1`（`src/app/viewer.rs:459`）本來就會鎖住，但 `capabilities.editable` 也要跟著 false。
8. **縮圖**：`decode_thumbnail()` 走 `open_source()`＋`frame(0)`，**只取第 1 頁**，正確；`ThumbKey` 沒有頁號，剛好吻合。若 open 時就計頁，縮圖 lane 只多付 0.3–0.6 ms/100 頁。
9. **順手要修的兩個既有 bug**（都在 v1 的 `src/decode/tiff.rs`）：① crate 的 `TiffError::UnsupportedError` 被 `corrupt()` 吃成 `Corrupt`（CIELab／Palette 會誤報壞檔）；② 預設 `Limits.decoding_buffer_size = 256 MiB` 讓 >89 MP 的 RGB 頁在達到 spec 的 375 MP 規則前就 `LimitsExceeded`（也是 `Corrupt`）。另外 `read_image()` 對 planar 只讀第一平面且官方標「intent to deprecate」→ 改用 `read_image_to_buffer()` 重用 buffer（實測快 ~8%）。

---

## 1. 版本與現況

crates.io API（2026-12-10，`curl -H "User-Agent: …" https://crates.io/api/v1/crates/tiff`）：

| 欄位 | 值 |
| --- | --- |
| 最新版 | **0.11.3**（`max_version`＝`newest_version`，即已無更新的 0.11.x） |
| 最後更新 | 2026-02-10 |
| License | MIT |
| Repo | [image-rs/image-tiff](https://github.com/image-rs/image-tiff) |
| 下載數 | 178,341,932 |

專案現況：`Cargo.toml` 寫 `tiff = "0.11"`，`Cargo.lock` 鎖 0.11.3。v1 的 `src/decode/tiff.rs` 用法（全部在一個函式裡）：

`Decoder::new(BufReader<File>)` → `dimensions()` → `colortype()` → `get_tag_u8_vec(Tag::Unknown(34675))`（ICC）→ `reject_variant()`（YCbCr／Lab／Multiband）→ `read_image()` → 轉 RGBA → `frame_count = 1`、`editable = true`。`frame(0)` 第一次回傳快取、之後重開檔案；`index != 0` 直接 `Corrupt`。

v1.1 要改的就是「`frame_count` 從 1 變成頁數、`frame(i)` 從『只准 0』變成『seek 到第 i 頁』」，其餘轉檔邏輯可以沿用。

---

## 2. 頁數：API 與成本

### 2.1 可用的 API（0.11.3 全部確認存在）

| 方法 | 行為 | 原始碼 |
| --- | --- | --- |
| `Decoder::new(r)` | 讀 header（`II`/`MM`＋42／BigTIFF 43）＋第一個 IFD，**已解析出第 1 頁的 `Image`** | `decoder/mod.rs:786-868` |
| `dimensions()` / `colortype()` | 當前頁的寬高／色彩型別 | `mod.rs:875,879` |
| `more_images()` | `next_ifd.is_some()`，**O(1) 布林值**，不讀檔 | `mod.rs:967-969` |
| `next_image()` | 讀下一個 IFD 並建 `Image`（**只解析 tag，不解碼像素**） | `mod.rs:960-964` |
| `seek_to_image(i)` | 跳到第 `i` 個 IFD（見第 3 節） | `mod.rs:893-932` |
| `ifd_pointer()` | 當前頁的 directory offset（`IfdPointer(u64)`） | `mod.rs:884-886` |
| `read_directory(ptr)` | 讀任意 offset 的 IFD，但**不更新 decoder 的索引**、**不做 cycle 檢查** | `mod.rs:1112-1114` |
| `read_image()` / `read_image_to_buffer()` | 解碼當前頁（後者重用 buffer） | `mod.rs:1409,1467` |
| `get_tag_*` 系列 | 讀當前頁的 tag（`Orientation`、`IccProfile`…） | `mod.rs:1612-1669` |

**沒有**頁數 API：`src/` 內唯一的 `len()` 是 `Directory::len()`（tag 數量，`directory.rs:70`），不是頁數。

### 2.2 實測：掃描成本

fixture 用 `tiff` 自己的 encoder 產生（`probe gen`）；數字是 5 次取最小、release build。

| Fixture | 頁數／每頁 | strips/頁 | `new()`（含 IFD0） | 走完整條鏈 | 每頁 |
| --- | --- | --- | --- | --- | --- |
| `pages100.tif` | 100 × 128² RGB8 | 1 | 6.5–7.5 µs | **250–650 µs** | 2.5–6.5 µs |
| `strips30.tif` | 30 × 512×683 RGB8 | 2 | 8.2 µs | 177–394 µs | 6.1–13.6 µs |
| `a4.tif` | 2 × 2480×3508 RGB8 | 26 | 16.7 µs | 25–34 µs | 25 µs |
| `big3.tif` | 3 × 2048×1536 RGB8 | 10 | 9.0 µs | 20–37 µs | 10–18 µs |
| `vary.tif` | 3 頁不同尺寸／色彩型別 | 1 | 6.7 µs | 13 µs | 6.6 µs |

- 100 頁的掃描是 **0.3–0.6 ms**：對 300 ms 的縮圖預算、1.5 s 的換頁預算都是誤差。實務上「開檔就數頁」完全可行。
- 每頁成本隨 **strip 數**（`StripOffsets`／`StripByteCounts` 值是 out-of-line，每個 tag 一次 seek＋read）與 **IFD 在檔案中的位置**成長：A4（26 strips）25 µs/頁，是同一次量測裡 `pages100`（1 strip）的 4 倍。libtiff 預設讓一個 strip ≈8 KB，A4 RGB 會是 ~3500 strips/頁 → 估計 ~3 ms/頁、100 頁 ~0.3 s。**工程判斷：仍可接受（換頁預算 1.5 s），但這是掃描成本的實際上界，值得在 §4.7 寫一句。**
- `more_images()` 本身量到 1e6 次 75 ns（含迴圈），可視為免費。
- 每頁成本 ≈ 讀 12 bytes/entry 的 IFD 表＋約 10 個 tag 的值（含 `StripOffsets`／`StripByteCounts` 陣列）。**每頁的 strip 越多越貴**：`chunk_offsets`／`chunk_bytes` 是 `Vec<u64>`，成本 O(strips)。encoder 固定把一頁的 strip 控制在 ~1 MB，所以本機造不出「rows_per_strip=1、上千 strip」的極端檔（列為「待確認」）。
- 索引記憶體：走完 100 頁 RSS 2924 → 2924 kB（**量測無變化**，< 4 kB/頁的理論值）。

### 2.3 更便宜的「只數頁」：`read_directory` 迴圈

```rust
let mut n = 1u32;
let mut ptr = decoder.ifd_pointer().unwrap();
while let Some(next) = decoder.read_directory(ptr)?.next() {  // 只讀 IFD 表
    n += 1;
    ptr = next;
}
```

同一次量測，`read_directory` 迴圈是 **2.2–4.8 µs/頁**（100 頁 267 µs），比 `next_image()` 快 1.5–5 倍且大致平坦（不讀 strip 陣列）。代價：`read_directory` 不檢查 cycle（官方文件明講），必須自己加上限（例如 65 535）；而且它**不會**把 offset 放進 decoder 的 `ifd_offsets`，之後第一次 `seek_to_image(i)` 仍要重新往前走。**工程判斷：不值得**——用 `next_image()` 迴圈，順便讓索引暖機、也順便驗證每個 IFD 是影像；真的遇到超大檔案再換。

### 2.4 鏈斷掉會怎樣（實測）

把第 1 頁的 next-IFD 指標指到 0xFFFFFF00（`fixtures/photo_badchain.tif`）：

- 走鏈停在 2 頁，錯誤 `failed to fill whole buffer`（`IoError`）。
- 錯誤後 `more_images()` 變 `false`。
- `seek_to_image(2)`（未訪問頁）→ `FormatError(ImageFileDirectoryNotFound)`；**`seek_to_image(0)`／`(1)` 仍可用**（已訪問的 offset 有快取）。
- 原因：`next_ifd()` 先 `take()` 再讀，讀失敗就把鏈頭丟了（`mod.rs:934-955`），decoder 無法恢復；重開 decoder 也只會撞同一面牆。

→ 對「頁數」的語意：**走鏈得到的頁數是下限**，不是檔案真正有幾個目錄。第 11 節的限制要寫。

### 2.5 官方範例有雷

0.11.3 新增的 `examples/tiff-ls.rs` 迴圈長這樣：

```rust
loop {
    ls_dir(&mut reader);
    if !reader.more_images() { break; }
}
```

**漏了 `reader.next_image()`**，多頁檔會無限迴圈（單頁檔剛好正常）。不要照抄；正確寫法是 `if !more_images() { break } next_image()?`。

---

## 3. 隨機存取：第 N 頁怎麼到

### 3.1 `seek_to_image` 的語意（`mod.rs:893-932`）

- `ifd_index` 是「鏈上第幾個 IFD」，不是 offset。
- decoder 內部有 `ifd_offsets: Vec<IfdPointer>`：走過的頁都記著。
- `ifd_index < ifd_offsets.len()` → **單次 `read_directory` ＋ `Image::from_reader`**（約 3 µs）。
- 否則用內部的 `next_ifd` 往前走到目標（走過的頁順便進 `ifd_offsets`），到目標再重讀一次該 IFD。
- 超過最後一頁 → `FormatError(ImageFileDirectoryNotFound)`。
- **沒有**「給 offset 跳到某頁」的公開 API；`ifd_pointer()` 只給當前頁，`read_directory(ptr)` 能讀任意 offset 但不會建立索引。

### 3.2 實測（`pages100.tif`）

| 情境 | 時間 |
| --- | --- |
| 全新 decoder → 第 1 頁 | 11.4 µs |
| 全新 decoder → 第 99 頁（要走 98 頁） | ~184 µs（負載下量到 445 µs） |
| 走完整條鏈後 → 第 0 頁（往回） | 3.4 µs |
| 同上 → 中間頁 | 3.4 µs |
| 同上 → 最後一頁 | 2.9 µs |
| 走完整條鏈後 → 第 100 頁 | `FormatError(ImageFileDirectoryNotFound)` |

### 3.3 建議

開檔時走一次鏈（第 2.2 節的 0.3–0.6 ms），把 `page_count` 記進 `SourceMeta`，之後任何頁都是 O(1) 的 3 µs。若改成「每次換頁都 `Decoder::new`＋迴圈」，每次換頁都要重讀 header 並走 N 頁（第 99 頁 ~0.2 ms，仍在預算內但沒必要），而且會多開一次檔。

注意 `next_image()` 之後 `current_ifd` 會變；`frame(i)` 一律先 `seek_to_image(i)` 再讀 tag／解碼，不要依賴「decoder 剛好停在哪」。

---

## 4. 每頁的 dimensions／Orientation／ICC

### 4.1 實測（`vary.tif`，三頁刻意做不同）

```
page 0: dims=(64, 64)   colortype=RGB(8)  orient=1  icc="icc-A"       decode=U8(12288)
page 1: dims=(128, 96)  colortype=RGB(8)  orient=6  icc="icc-B-longer" decode=U8(36864)
page 2: dims=(32, 200)  colortype=Gray(8) orient=3  icc=None          decode=U8(6400)
```

`dimensions()`、`colortype()`、`get_tag_u32(Tag::Orientation)`、`get_tag_u8_vec(Tag::IccProfile)` 都是**當前頁**的值，每頁可以完全不同。ICC tag 的 id 是 34675；crate 有現成的 `Tag::IccProfile`（v1 用 `Tag::Unknown(34675)`，可順手換掉）。

### 4.2 三個要注意的坑

1. **不繼承上一頁的 tag**。`Image::from_reader` 的註解（`image.rs:164-165`）：「If they are not explicitly specified, those tags are reset to their default values and not carried from previous images.」TIFF 6.0 允許省略 `Compression`／`BitsPerSample` 等並沿用前一頁，這個 crate 不支援。後果：依賴繼承的檔可能用預設值解出錯誤結果或直接失敗 → 第 11 節限制。
2. **`NewSubfileType` 完全沒過濾**。主鏈上的每一頁都會算一頁，包含某些寫入器塞在主鏈的縮圖頁。要「跳過縮圖頁」得自己讀 tag 254，v1.1 **不做**（列限制）。
3. **ICC 有自己的上限**。`Limits.ifd_value_size` 預設 1 MiB，超過的 ICC 讀取會 `Err`；v1 現在用 `.ok()` 吞掉並落回 EXIF 的 ICC → 大 ICC 會靜默消失。現況可接受，寫進限制即可。

### 4.3 Orientation 的來源要換

`SourceMetadata.orientation` 只有一份：`read_metadata()` 只對 JPEG／PNG／WebP 取容器內的 ICC／EXIF（`metadata.rs:22-45`），TIFF 走 `kamadak-exif` 的 primary IFD。多頁 TIFF 的每頁 Orientation 必須從當頁 tag 讀（tag 274），並放進回傳的 `Frame.orientation`（`Frame` 本來就有這個欄位，契約不用改）。

---

## 5. photometric 與 `ExtraSamples` 的逐頁行為

把 `photo.tif` 的第 N 頁 `PhotometricInterpretation` 就地改成 6／8／9（`patch_photometric.py`）後逐頁實測：

| 該頁內容 | `colortype()` | `read_image()` | v1 現在的行為 | 應為 |
| --- | --- | --- | --- | --- |
| RGB8／CMYK8／Gray8 | `RGB(8)`／`CMYK(8)`／`Gray(8)` | OK | ✅ | ✅ |
| RGB8 ＋ `ExtraSamples=[2]`（alpha） | `RGBA(8)` | OK | ✅ **會接受**（spec 寫「Unsupported」是錯的） | ✅ |
| Gray8 ＋ `ExtraSamples=[2]` | `Multiband{8,2}` | OK | `Unsupported`「multiband」 | ✅ |
| YCbCr，subsampling **(1,1)** | `YCbCr(8)` | **OK，回 Y/Cb/Cr 位元組（不是 RGB）** | `Unsupported`「YCbCr」（靠 colortype 擋） | ✅ 必須擋 |
| YCbCr，subsampling (2,2) 或 tag 缺＋非 JPEG | `YCbCr(8)` | `Err(UnsupportedError(ChromaSubsampling))` | `Unsupported` | ✅ |
| CIELab（photometric 8） | **`Err(UnsupportedError(InterpretationWithBits))`** | `Err` | **`Corrupt`** ❌ | `Unsupported` |
| IccLab（photometric 9） | `Lab(8)` | `Err(UnsupportedColorType)` | `Unsupported` | ✅ |
| RGBPalette（3）／TransparencyMask（4） | `Err(UnsupportedError)` | `Err` | **`Corrupt`** ❌ | `Unsupported` |
| 未知 photometric | `Err(UnknownInterpretation)` | `Err` | `Corrupt` | `Corrupt`（合理） |

重點：

- **不是「每頁都一樣回 `Unsupported`」**：同一個檔裡第 1 頁可能可看、第 2 頁 CIELab 直接失敗、第 3 頁 IccLab 被拒。逐頁判定是必要的。
- **YCbCr 不會在 `colortype()` 階段失敗**。subsampling (1,1) 的合法 YCbCr 頁連 `read_image()` 都會成功，只是位元組是 Y/Cb/Cr 而不是 RGB（`probe tags fixtures/ycbcr.tif` 實測 12288 bytes）。所以 v1 現在「先 `colortype()` 再 `reject_variant()` 再 `read_image()`」的順序是**正確且必要**的，v1.1 不要改成「先解碼再看錯誤」。
- **錯誤映射要修**。`reject_variant()` 只擋得住 crate 回得出 `ColorType` 的情況；crate 直接回 `TiffError::UnsupportedError` 的情況（CIELab、Palette、TransparencyMask）現在被 `corrupt()` 變成 `Corrupt`，與 spec §4.7「CIELab → `Unsupported`」矛盾。建議在 `open()`／`frame()` 共用的地方做：

```rust
fn map_tiff(path: &Path, err: tiff::TiffError) -> ViewerError {
    use tiff::TiffError::*;
    match err {
        UnsupportedError(_) => ViewerError::Unsupported { format: Format::Tiff, detail: err.to_string() },
        FormatError(_)     => ViewerError::corrupt(err.to_string()),
        LimitsExceeded     => ViewerError::ResourceLimit { .. },   // 第 6.3 節的 256 MiB 問題
        IoError(e)         => ViewerError::Io { path: path.to_path_buf(), kind: e.kind() },
        IntSizeError       => ViewerError::corrupt(err.to_string()), // 檔案謊報尺寸
        UsageError(_)      => ViewerError::internal(err.to_string()),
    }
}
```

---

## 6. 成本：解碼、記憶體、只解當前頁

### 6.1 解碼（`read_image()`，release，5 次最小值）

| 頁面 | 位元組 | 每頁時間 | 吞吐 |
| --- | --- | --- | --- |
| 128² RGB8 | 49 KB | 16.7 µs | ~2.9 GB/s |
| 512×683 RGB8 | 1.0 MB | 259 µs | ~4 GB/s |
| 2048×1536 RGB8（3.1 MP） | 9.4 MB | 2.5 ms | ~3.7 GB/s |
| 2480×3508 RGB8（A4 300 dpi、8.7 MP） | 26.1 MB | **4.5–7.6 ms** | 3.4–5.8 GB/s |
| 同上，deflate 壓縮 | 26.1 MB | **10.3 ms** | ~2.5 GB/s |

換頁的 1.5 s 預算對 TIFF 有 **100 倍以上餘裕**；就算 24 MP 的掃描頁（估計 ~20 ms）也一樣。**工程判斷：不需要 prefetch、不需要 page cache**（PDF 每頁要 spawn 一個 `pdftoppm`，才需要那套）。

### 6.2 記憶體：一次只駐留一頁

`Decoder` 的欄位（`mod.rs:511-525`）只有 `current_ifd`／`next_ifd`／`ifd_offsets`／`seen_ifds`／`image`（tag 與 chunk offset 表），**沒有像素快取**；`read_image()` 回傳 `Vec` 由呼叫端擁有。實測 A4 兩頁：

```
start VmRSS=2656 kB VmHWM=2660 kB
page 0: decoded 26099520 bytes; VmHWM=28160 kB
page 1: decoded 26099520 bytes; VmHWM=28356 kB
```

峰值 = 基線 + **一頁**（8.7 MP → 26 MB 解碼 buffer；轉成 RGBA 再加 35 MB，由既有 `Pyramid` 管）。100 頁的檔案不會比 2 頁多佔記憶體。

選配：`read_image_to_buffer(&mut buf)` 可以跨頁重用同一個 buffer（官方標「`read_image` intent to deprecate」，理由正是這個）。實測 A4：**4.53 ms/頁 vs 4.93 ms/頁**（快 ~8%，且沒有每次配置的抖動）。它另外修掉 planar 的 bug（見第 11 節第 7 條）。

### 6.3 `Limits` 的 256 MiB 天花板（spec 衝突）

`Limits::default()`：`decoding_buffer_size = 256 MiB`、`intermediate_buffer_size = 128 MiB`、`ifd_value_size = 1 MiB`（`mod.rs:497-505`）。`DecodingResult::new`（`mod.rs:80-92`）在 `size > decoding_buffer_size / size_of::<T>()` 時回 `LimitsExceeded`。實測把上限調成 1 MiB 後讀 A4 頁（26 MB）→ `Err(LimitsExceeded)`。

換算：**RGB8 頁 > 89.5 MP、RGBA8 > 67 MP、Gray8 > 268 MP 就會失敗**——比 spec §4.7 的「>375 MP 才 `ResourceLimit`」更早，而且是回 `Corrupt`（現在）或 `ResourceLimit`（修好映射後）。v1.1 應該對齊：

```rust
let mut limits = tiff::decoder::Limits::default();
limits.decoding_buffer_size = 1_500_000_000;   // spec §3.5 的 decoded 預算
limits.intermediate_buffer_size = 1_500_000_000;
Decoder::new(reader)?.with_limits(limits)
```

（`Limits` 是 `#[non_exhaustive]`，只能 `default()` 後改欄位。）375 MP 的 `ResourceLimit` 仍然在 `check_size()` 先擋，兩者不衝突。

---

## 7. 契約：`frame_count`／`Capabilities.multi_page`／Page

### 7.1 建議的 `SourceMeta`（多頁 TIFF）

```rust
SourceMeta {
    format: Format::Tiff,
    frame_count: page_count,              // 頁數，不是動畫格數
    delays: Vec::new(),                   // 只有 Animation 有值
    orientation: page1.orientation,       // Frame 每頁自己再帶一份
    icc_profile: page1.icc,
    size: page1.size,                     // §3.2：UI 在第一張 texture 前的尺寸
    capabilities: Capabilities {
        scalable_render: false,
        animation: false,
        multi_page: page_count > 1,
        editable: page_count == 1,        // 第 8 節
    },
}
```

- **Page 不是 Animation**：`delays` 空、`animation = false`；`viewer.rs:696` 的 `playing = animation && frame_count > 1` 自然不會播放。`frame(index)` 的 `index` 對 TIFF 就是頁號（與 PDF 相同），契約不用改。
- **`Capabilities.multi_page` 目前沒有任何消費端**：`src/` 內只有 `src/core/types.rs:376` 的定義（grep 過，沒有讀取端）。v1.1 要真的拿它當換頁指令的啟用條件，否則等於裝飾。
- **Page 不是 Still**：`GLOSSARY.md:34` 現在寫「**Animation**、多頁文件（PDF）與影片 **Playback** 都不是 **Still**」，要改成「多頁文件（PDF、多頁 TIFF）」。
- **指令數不變（19）**：TIFF 換頁與 PDF 換頁共用同一組 page 指令，不要為 TIFF 再加兩個。

### 7.2 每頁尺寸不同 → v1 engine 會擋（必須選邊）

`render_frame()`（`src/app/engine.rs:911-917`）：

```rust
if frame.size() != image.meta.size {
    events.send(InternalEvent::Failed { error: ViewerError::corrupt("animation frame size changed") });
    return;
}
```

而且 `Event::FrameReady { gen, index, pixels }`（`§3.2`）**沒有尺寸**，viewer 的 fit 目標走 `pending_fit_target()`（`viewer.rs:811-819`）——就算硬塞進去，狀態列與 Fit 也會用舊尺寸。選項：

| 選項 | 內容 | 成本 |
| --- | --- | --- |
| **A** | §4.7 寫「多頁 TIFF 各頁尺寸必須相同；不同 → 該頁 `Unsupported`」 | 0；`frame()` 比對 `size` 即可。醜，但 v1.1 是「可看＋換頁」第一刀 |
| **B**（建議） | `FrameReady` 加 `size: Size`（或新增 `PageReady`），engine 對 `multi_page` 來源放寬不變量，換頁後重算 fit／狀態列 | 一個事件欄位＋engine 一條 if＋viewer 換頁分支；PDF 混合頁面尺寸同樣受益 |

**工程判斷**：選 B。理由：PDF 的頁面尺寸本來就可能不同（A4 混合 A3），若不改，PDF 換頁也得套同一條限制，等於把一個格式的問題複製到兩個；而且 `Frame` 已經帶 `orientation`／`icc_profile`，尺寸只是少一個欄位。

### 7.3 狀態列

§5.7 的 `索引／總數` 是目錄索引，不是頁碼。多頁來源要另一個 slot 顯示 `3/12`（PDF 也一樣）。這是 D2 的 UX 決定，研究只確認：**`frame_count` 就是那個 12**，且 `multi_page` 可以直接當「要不要顯示」的開關。

---

## 8. 編輯語意：多頁唯讀、單頁可編輯

- **多頁 TIFF：`editable = false`**（不進 Edit／Save As，等同 §6.5.1 的 PDF 那一列）。
- **單頁 TIFF：不動**，維持 v1 的 `editable = true`、`frame_count = 1`、輸出 `.png`／`.jpg`。

理由（可貼進 spec）：

1. `SaveRequest` 只有 `target` ＋ `EncodeOptions`（JPEG／PNG），**沒有頁號**；「另存第 3 頁」需要新欄位與 UI（頁選擇器），是另一張票。
2. 逐頁 metadata（EXIF／ICC／Orientation）讓「存哪一頁、帶哪份 metadata」變成一串決策，v1.1 的範圍是「可看＋換頁」。
3. 現有 UI 守門已經一致：`viewer.rs:459` 的 `editable_still = capabilities.editable && meta.frame_count == 1`。多頁時 `frame_count > 1` 本來就鎖住旋轉／裁切／Undo／Save；但 `capabilities.editable` 也要跟著 false，否則 `?` 覆蓋層與狀態列會說謊。

單頁 TIFF 的 §6.5.1 那一列可以原樣保留（「第 1 頁；frame_count = 1」），多頁則新增一列或改成「單頁 ✅／多頁 ❌」。

---

## 9. 縮圖：只取第 1 頁足夠

- 路徑：`Engine::thumb_lane` → `decode::decode_thumbnail()` → `open_source()` ＋ `frame(0, Fast)`（`src/decode/mod.rs:155-176`）。**只解第 1 頁**，符合「封面」語意。
- `ThumbKey` 沒有頁號（`path/mtime/size/schema/px`），快取天然就是「這個檔的封面」；多頁 TIFF 不需要改 key。
- 成本：第 1 頁解碼（A4 ≒ 5–11 ms）＋縮放。若 `open()` 順便計頁，縮圖 lane 多付 0.3–0.6 ms/100 頁——在 300 ms 預算內，**可以直接計頁、不必特例**。真的要省，再給 `open()` 一個 `count_pages: bool`。
- 注意：`decode_thumbnail()` 對 TIFF 會先解析整條鏈（若 open 計頁）才解第 1 頁；目錄裡放 500 頁的掃描檔，每個縮圖多 ~2.5 ms，仍可接受。

---

## 10. 建議的 v1.1 TIFF `ImageSource` 設計

```rust
pub struct TiffSource {
    decoder: Decoder<BufReader<File>>,
    page: u32,                     // 目前 decoder 停在哪一頁（僅供診斷）
    page_count: u32,
    buf: DecodingResult,           // 重用，避免每頁重新配置（read_image_to_buffer）
    path: PathBuf,
    meta: SourceMeta,
    first: Option<Frame>,          // 第 1 頁快取（open 時已解好）
}

pub fn open(path: &Path, metadata: SourceMetadata) -> Result<Box<dyn ImageSource>, ViewerError> {
    let mut decoder = Decoder::new(BufReader::new(File::open(path)?))
        .map_err(|e| map_tiff(path, e))?
        .with_limits(limits_for_spec());           // 第 6.3 節
    let mut buf = DecodingResult::U8(Vec::new());        // 跨頁重用
    let first = read_page(&mut decoder, &mut buf)?;      // colortype → reject → convert
    let page_count = count_pages(&mut decoder, 65_535)?; // 第 2 節：more_images + next_image
    decoder.seek_to_image(0).map_err(|e| map_tiff(path, e))?; // 回到第 1 頁
    // meta：frame_count = page_count、multi_page = page_count > 1、editable = page_count == 1
    ...
}

impl ImageSource for TiffSource {
    fn frame(&mut self, index: u32, _req: &RenderRequest) -> Result<Frame, ViewerError> {
        if index >= self.page_count { return Err(ViewerError::corrupt("page index out of range")); }
        if index == 0 { if let Some(f) = self.first.take() { return Ok(f); } }
        self.decoder.seek_to_image(index as usize).map_err(|e| map_tiff(&self.path, e))?;
        read_page(&mut self.decoder, &mut self.buf)     // 同上，改走 read_image_to_buffer
    }
}
```

要點：

1. `Decoder<BufReader<File>>` 是 `Send`（docs.rs 的 auto trait 實作、`File`／`BufReader` 都是 `Send`），可以放進 `Box<dyn ImageSource>`；生命週期跟著 **Generation**，換圖就丟。
2. 開檔順序：**先解第 1 頁（要它的 ICC／Orientation／尺寸）→ 再走鏈計數 → 再 `seek_to_image(0)`**。第 1 頁的解碼結果留著給 `frame(0)`，不重複解。
3. `frame(i)` 一律 `seek_to_image(i)` 再讀 tag；不要假設 decoder 停在哪。頁索引愈界回 `Corrupt`（現有 `frame()` 對 `index != 0` 就是回 `Corrupt`，語意沿用）。
4. `read_page` 沿用 v1 的 `reject_variant()`＋`convert_*()`，但把錯誤換成 `map_tiff`；`read_image_to_buffer` 取代 `read_image`（重用 buffer、修 planar）。
5. 若選第 7.2 節的 A：`frame(i)` 額外比對 `size == meta.size`，不同就 `Unsupported { detail: "page size differs" }`。若選 B：照傳 `Frame`，由 engine 更新尺寸。

### 10.1 給 D2 的可貼規格參數

- **§3.2**：`Capabilities.multi_page`＝「這個來源有 >1 頁可換」；`SourceMeta.frame_count` 對 Page 型來源是頁數；`Frame` 的 `orientation`／`icc_profile` 逐頁有效；若採 B，`FrameReady` 加 `size`。
- **§4.2 TIFF 列（v1.1）**：「可看＋換頁（第 1–N 頁）；`frame_count`＝頁數；`multi_page`＝頁數>1；不解碼非當前頁」；`tiff = "0.11"`（0.11.3）、MIT、內建、T0 不變。
- **§4.3**：Command 仍是 **19**；TIFF 換頁與 PDF 共用同一組 page 指令。
- **§4.7**（逐條）：
  - 頁數靠走 IFD 鏈取得（無 count API）；鏈中斷時，中斷點之後的頁不可達，頁數為下限。
  - 每頁可有不同的尺寸、Orientation、ICC、photometric、compression；crate 不繼承上一頁省略的 tag。
  - YCbCr（subsampling 1,1）`read_image` 會成功但回非 RGB 位元組 → 必須靠 `colortype()` 拒絕；CIELab／RGBPalette／TransparencyMask 在 `colortype()` 就 `UnsupportedError`。
  - RGB+alpha 會變 `RGBA` 並可顯示；gray+alpha 變 `Multiband` → `Unsupported`（v1 的「`ExtraSamples` 一律 Unsupported」要改成這樣寫）。
  - 主鏈上的縮圖頁（`NewSubfileType` bit 0）也算一頁，不過濾。
  - 單頁 > 89 MP（RGB8）會被 crate 的預設 256 MiB 解碼上限擋住 → `with_limits` 對齊 §3.5 預算。
- **§6.5.1**：TIFF 列拆成「單頁 ✅（輸出 `.png`／`.jpg`）／多頁 ❌ 唯讀」；§6.5.5 補「多頁 TIFF 不能 Edit／另存（沒有頁選擇器）」。
- **§10.3**：把「多頁 TIFF 換頁」從「v1.1／v2」移到 v1.1（這張票就是在做它）；PDF 單頁匯出維持另開票。
- **§8 驗收**：換頁 ≤1.5 s（實測 5–11 ms/頁）；開檔計頁 ≤5 ms（100 頁實測 0.3–0.6 ms）；fixtures 用 `tiff::encoder` 在測試裡生成（見第 12 節），不要進版控大檔。
- **§3.5**：Page 換頁**不新增快取層**；換頁只重解當前頁，`Pyramid` 沿用既有 1.5 GB 預算。

---

## 11. 限制清單（給 §4.7）

1. **沒有頁數 API**：`more_images()`／`next_image()` 走鏈，O(頁數)；100 頁 ~0.3–0.6 ms。
2. **鏈壞 = 尾端不可達**：第一個壞 IFD 之後全部拿不到（`next_ifd` 被 `take()` 掉），已訪問頁仍可 seek。頁數是下限。
3. **不繼承省略的 tag**：依賴 TIFF 6.0 tag 繼承的檔可能解錯或失敗。
4. **`NewSubfileType` 不過濾**：主鏈上的縮圖頁會顯示成頁。
5. **每頁尺寸可不同**，v1 engine 目前會把不同尺寸的頁判成 `Corrupt`（第 7.2 節）。
6. **photometric 逐頁判定**：YCbCr 必須在 `colortype()` 階段擋；CIELab／Palette 等 crate 直接報 `UnsupportedError`，v1 現在誤分類成 `Corrupt`。
7. **planar（`PlanarConfiguration=2`）**：`read_image()` 只讀第一個平面（官方文件明講，且標 intent to deprecate），v1 的 `convert()` 會因長度不足回 `Corrupt("TIFF scan is truncated")`；改用 `read_image_to_buffer()` 並檢查 `complete_len` 可修。
8. **解碼上限 256 MiB**（預設）小於 spec 的 375 MP 規則；ICC > 1 MiB 讀不到（v1 靜默落回 EXIF）。
9. **JPEG 壓縮頁（compression=7）** 走 zune-jpeg；YCbCr 頁仍報 `ColorType::YCbCr`，v1 一律拒絕（見第 12 節）。
10. **沒有「頁標題」概念**：`ImageDescription` 之類的 tag 要自己讀才能當頁名，v1.1 不做。

---

## 12. 待確認／未驗證

- **JPEG 壓縮（compression=7）的 YCbCr 頁**：crate 註解說「JPEG library does upsampling for us」（`image.rs:748-761`），若 zune-jpeg 輸出已是 RGB，這類頁其實可看，但 `colortype()` 仍回 `YCbCr` → v1 會拒絕。encoder 不支援寫 JPEG 壓縮，**未能造 fixture 驗證**。v1.1 先維持拒絕，寫進限制。
- **大量 strip 的頁**（`rows_per_strip=1`，上千 strip）：encoder 固定 ~1 MB/strip，造不出來；成本公式是 O(strips)，每頁 `chunk_offsets`／`chunk_bytes` 各 8 bytes/strip。
- **`tiff` 0.12**：是否有 `num_images()` 或 planar 修正未查（v1 pin 0.11，不影響本票）。
- **SubIFD 多頁（DNG 類）**：不在主鏈、不算頁；`.dng` 走 `Format::Raw`（`src/decode/mod.rs:55`），不受影響。
- **BigTIFF**：`Decoder::new` 支援 magic 43，`ifd_pointer()` 是 `u64`；本票未實測 >4 GB 檔（fixture 造不起來），頁數邏輯與 classic TIFF 相同。

---

## 13. 重現方式

```sh
export CARGO_HOME=/home/av_user/my_dev/image-viewer/.worktrees/_scratch/cargo-home
export CARGO_TARGET_DIR=/home/av_user/my_dev/image-viewer/.worktrees/_scratch/target-research-tiff
cd /home/av_user/my_dev/image-viewer/.worktrees/_scratch/research-tiff/probe
cargo build --offline --release
P=../target-research-tiff/release/tiff-pages-probe

$P gen fixtures/                      # 產生 fixtures（encoder 寫多頁）
$P walk      fixtures/pages100.tif    # 頁數／掃描成本／more_images 成本
$P countptr  fixtures/pages100.tif    # 只讀 IFD 表的便宜版
$P seek      fixtures/pages100.tif    # 隨機存取（fresh / visited / 越界）
$P decode    fixtures/a4.tif          # 每頁解碼成本
$P reuse     fixtures/a4.tif          # read_image_to_buffer 重用
$P mem       fixtures/a4.tif          # 一次只駐留一頁（VmHWM）
$P tags      fixtures/vary.tif        # 逐頁 dims/colortype/orientation/ICC
$P tags      fixtures/alpha.tif       # ExtraSamples：RGBA / Multiband
$P tags      fixtures/ycbcr.tif       # YCbCr(1,1) read_image 成功
python3 patch_photometric.py fixtures/photo.tif fixtures/photo_lab.tif 2 8
$P tags      fixtures/photo_lab.tif   # CIELab → colortype Err
python3 poison_chain.py fixtures/photo.tif fixtures/photo_badchain.tif 1
$P poison    fixtures/photo_badchain.tif
```

原始輸出在 `.worktrees/_scratch/research-tiff/out/{walk,seek,decode,decode-a4,decode-big3,tags,photometric,ycbcr,poison,count-vs-walk}.txt`。

fixture 清單（全部由 `probe gen` 產生，無外部下載；photometric／badchain 變體再由上面兩支 Python 腳本就地改 tag）：`pages100.tif`（100×128²）、`strips30.tif`（30×512×683，2 strips/頁）、`big3.tif`（3×2048×1536）、`a4.tif`／`a4_deflate.tif`（2×2480×3508）、`vary.tif`（3 頁不同尺寸／Orientation／ICC）、`alpha.tif`（RGBA／Gray+alpha／RGB+alpha）、`ycbcr.tif`、`cmyk.tif`、`photo*.tif`（photometric 變體）、`photo_badchain.tif`。

**給 v1.1 測試的建議**：`tiff` 已經是依賴，`tests/decoders.rs` 可以直接用 `TiffEncoder::write_image()` 連續寫 3 頁（尺寸不同、Orientation 不同）當 fixture，不需要版控二進位檔；photometric 變體用第 13 節的 patch 手法在測試裡改一個 SHORT tag 即可。

---

## 14. 依據

- 版本／授權：[crates.io API `tiff`](https://crates.io/api/v1/crates/tiff)（2026-12-10）。
- API 文件：[docs.rs tiff 0.11.3 `Decoder`](https://docs.rs/tiff/0.11.3/tiff/decoder/struct.Decoder.html)（`seek_to_image`、`more_images`、`next_image`、`read_image` 的 deprecation 說明、`read_directory` 的 cycle 警告）。
- crate 原始碼（`tiff-0.11.3`，`cargo-home/registry/src/`）：
  - `src/decoder/mod.rs:511-525`（Decoder 欄位）、`:786-868`（`new`）、`:893-932`（`seek_to_image`）、`:934-969`（`next_ifd`／`next_image`／`more_images`）、`:1112-1114`（`read_directory`）、`:1409-1419`（`read_image`）、`:1467-1478`（`read_image_to_buffer`）、`:80-92`（`DecodingResult::new` 的 `decoding_buffer_size` 檢查）、`:497-505`（`Limits` 預設）、`:1673-1675`＋`ifd.rs` `read_ifd`（只讀 IFD 表，不讀值）。
  - `src/decoder/image.rs:143-410`（`Image::from_reader`；`:164-165` tag 不繼承）、`:413-522`（`colortype` 映射）、`:748-761`（YCbCr subsampling 限制）。
  - `src/decoder/cycles.rs`（IFD 迴圈偵測；`next_image` 走這條，`read_directory` 不走）。
  - `examples/tiff-ls.rs`（0.11.3 的多頁列舉範例；迴圈漏 `next_image`）。
- v1 現況：`src/decode/tiff.rs`（209 行）、`src/decode/mod.rs:155-176`（`decode_thumbnail`）、`src/app/engine.rs:874-959`（`render_frame`；`:911` 尺寸不變量）、`src/app/viewer.rs:459`（`editable_still`）、`src/core/types.rs:373-397`（`Capabilities`／`SourceMeta`）。
- spec：`docs/spec/v1.md` §3.2（契約）、§4.2（TIFF 列）、§4.7（已知格式限制）、§5.6（指令表）、§5.7（狀態列）、§6.5.1（來源與輸出）、§6.5.5、§10.3（延後）。
- 詞彙：`GLOSSARY.md` **Page**／**Animation**／**Still**。
- 相關票：PDF 換頁研究（[#12](https://github.com/kotone-mygo/image-viewer/issues/12)）、D2 頁模型（[#21](https://github.com/kotone-mygo/image-viewer/issues/21)）、T2 規格（[#25](https://github.com/kotone-mygo/image-viewer/issues/25)）。
