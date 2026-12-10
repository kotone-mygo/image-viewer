# PSD：`psd` 0.3.5 的能力邊界

> 對應 issue：[kotone-mygo/image-viewer#16](https://github.com/kotone-mygo/image-viewer/issues/16)（地圖 [#11](https://github.com/kotone-mygo/image-viewer/issues/11)）
> 調查日期：**2026-12-10**。版本、API、crate 原始碼與 issue 狀態皆為當日查證；24 MP 數字為當日在本機（WSL2、release）的單次量測，不是 release gate。
> 方法：primary sources 為主——crates.io registry API、docs.rs、`psd` 0.3.5 的 `.crate` 原始碼（SHA `b3b01f0d`）、Adobe PSD 規格（adobe.com 擋非瀏覽器請求，讀 Wayback 2026-12-02 快照）、GitHub issue／PR。另以自建的最小 PSD fixture 實測行為，fixture 產生器與量測程式在 `.worktrees/_scratch/research-psd/`。
> 凡屬工程判斷而非查證事實，明確標示「工程判斷」。

---

## 0. TL;DR

1. **Composite 只有一條路**：`Psd::from_bytes(&[u8])` → `psd.rgba() -> Vec<u8>`（RGBA8，**infallible**，沒有 `Result`）。`flatten_layers_rgba()` 是「把圖層重新疊起來」，不是檔內 composite，而且忽略 blend mode，**不要用它**。
2. **真正可用的組合只有 RGB 8-bit（3 或 4 通道）**。CMYK 會把 K 當 alpha、Indexed 忽略調色盤、Lab 當 RGB；16-bit RGB 在 `rgba()` 直接 panic（issue #57 同症狀）；16-bit RLE 不報錯但 pixel mapping 錯；1／32-bit raw 回 `UnsupportedDepth`（RLE 不檢查）；PSB 在 header 就被拒。
3. **沒有記憶體上限**：header 允許 30000×30000，`rgba()` 無條件配置 `4×w×h`。實測 40-byte 的 10000×10000 空 composite 會配置 400 MB／耗時 0.56 s；30000×30000 是 3.6 GB。必須在呼叫 crate **之前**自行 preflight。
4. **「無 composite」不會回 `Corrupt`**：檔案在 image data 前結束 → panic；image data 區存在但 0 byte → 回一張 opaque black。可靠訊號是 image resource **1057 的 `hasRealMergedData`**，但 `psd` 0.3.5 把 resources 全丟掉。
5. **中繼資料全丟**：`resources()` 只回 Slices；ICC 1039、EXIF 1058、XMP 1060、thumbnail 1036 都只被跳過。ICC 要自己掃 resource block；v1.1 可先回 `None`（v1 本來就只假設 sRGB）。
6. **縮圖只能全解再 resize**：crate 沒有 partial／thumbnail API，`rgba()` 永遠整張。檔內雖有 1036 JPEG thumbnail，但 crate 不給，需自寫 parser；24 MP 全解（parse＋`rgba()`）實測 0.49–0.52 s。
7. **沒有值得在 v1.1 換的替代品**：`psd` master 只多一個未 release 的 visibility fix；PR #67（ICC＋16-bit fix）、#69（ZIP）都還 open。`zune-psd` 0.5.1 只做 composite、能力更窄；`ag-psd` 0.3.0 有 PSB／ZIP 但自述 vibe-coded、太新。**維持 `psd` 0.3.5＋限制＋preflight**。
8. **建議**：feature `psd` 預設開（T1 純 Rust，唯一新 crate 就是 `psd` 本身；`thiserror` 1 已在 lock）。v1.1 只支援 PSD v1、RGB 8-bit、3／4 通道、raw／RLE、有 composite；其他回 `Unsupported`；無 composite／全透明／壞檔回 `Corrupt`；>375 MP 或記憶體預算不足回 `ResourceLimit`。

---

## 1. 版本與維護狀態（2026-12-10）

| 項目 | 事實 | 來源 |
|---|---|---|
| crates.io 最新版 | **0.3.5**，2024-01-04 發布 | [crates.io API](https://crates.io/api/v1/crates/psd) |
| 下載量 | 275,174 次；近 90 天 113,830 次 | 同上（`recent_downloads`） |
| License | MIT OR Apache-2.0 | 同上 |
| 依賴 | 只有 `thiserror ^1`（edition 2018，無 `rust-version`） | `Cargo.toml` |
| GitHub | 285 stars、53 forks、33 open issues | [GitHub API](https://api.github.com/repos/chinedufn/psd) |
| 最後 commit | **2025-01-30**（`28357a2`，Fix layer visibility #56） | GitHub commits API |
| 最後 release | **2024-01-04**（0.3.5）；master 只比 0.3.5 多一個 visibility fix | 同上 |
| 未合併的關鍵 PR | [#67](https://github.com/chinedufn/psd/pull/67) ICC Profile support & 16 bit crash fix（2026-02-19，open）<br>[#69](https://github.com/chinedufn/psd/pull/69) compressed layers／ZIP（2026-05-07，open）<br>[#71](https://github.com/chinedufn/psd/pull/71) Handle out of bounds image data section（2026-06-21，open） | GitHub |
| 已知 panic／DoS | issue [#57](https://github.com/chinedufn/psd/issues/57)（16-bit `rgba()` OOB）、[#68](https://github.com/chinedufn/psd/issues/68)（ZIP panic）、[#70](https://github.com/chinedufn/psd/issues/70)（crafted PSD OOB slice） | GitHub |
| RustSec | 草稿 PR [advisory-db#2985](https://github.com/rustsec/advisory-db/pull/2985) 仍 open；`crates/psd/` 目錄 404 → **尚無已發布 advisory**（2026-12-10） | GitHub API |

**判讀**：R2「crate 停滯」成立，而且是「release 停滯但 repo 還有一點活動」：2024-01 後沒有新版，2026 年有人送 ICC／16-bit／ZIP 的修補，全部沒 merge。以 v1.1 的時間尺度，不能假設會等到 release。

---

## 2. Composite：API 與 24 MP 成本

### 2.1 實際簽名（docs.rs 與原始碼一致）

```rust
// src/lib.rs L86
pub fn from_bytes(bytes: &[u8]) -> Result<Psd, PsdError>;

// src/lib.rs L269
pub fn rgba(&self) -> Vec<u8>; // RGBA8, [R,G,B,A, ...], 無 Result

// src/lib.rs L205
pub fn flatten_layers_rgba(
    &self,
    filter: &dyn Fn((usize, &PsdLayer)) -> bool,
) -> Result<Vec<u8>, PsdError>;
```

- `from_bytes` **eager**：一次切出五個 major section，解析 layer/mask、image data、resources，並把 composite 各通道與**每一層**的 channel bytes 複製成 owned `Vec`（`&[u8].into()` → `Vec<u8>`）。沒有 streaming、沒有 skip-layer 選項。
- `rgba()` 只做「把 channel 0/1/2/3 交錯成 RGBA」；沒有 ICC／色彩轉換、沒有 resize、沒有 partial decode。無 alpha 通道時 alpha 填 255。
- `flatten_layers_rgba()` 從圖層重新合成，原始碼明寫 `ONE_MINUS_SRC_ALPHA`、忽略 blend mode（[src/lib.rs L195–L203](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/lib.rs#L195-L203)），issue #14 也討論到 adjustment layer／blend mode 的缺口。**它不是 composite 的替代路徑。**
- `PsdError` 是 `#[non_exhaustive]`，只有 Header／Layer／Image／Resource 四類；沒有「unsupported feature」這種分類，viewer 必須自己對照 header 判斷。

### 2.2 24 MP 實測（6000×4000 RGB 8-bit，合成 fixture）

環境：WSL2／WSLg、rustc 1.100.1、`--release`、單次量測、輸入檔案在 page cache。峰值 RSS 以 `/proc/self/status` 的 `VmHWM` 為準；「input dropped」指 parse 後先釋放檔案 bytes 再 `rgba()`。

| 變體 | 檔案大小 | `from_bytes` | `rgba()` | 峰值 RSS（input dropped） | 峰值 RSS（input 持有） | 輸出 |
|---|---:|---:|---:|---:|---:|---:|
| raw（compression 0） | 72.0 MB | 164 ms | 353 ms | 166 MB | ~240 MB | 96.0 MB |
| RLE（compression 1） | 1.15 MB | 1.3 ms | 493 ms | 97 MB | ~99 MB | 96.0 MB |

- 96 MB = `4 × 6000 × 4000`，這是 `rgba()` 的固定成本，與壓縮無關。
- raw 的 `from_bytes` 幾乎就是 memcpy 72 MB；RLE 只複製約 1.13 MB 壓縮資料。**兩者都會把 layer/mask section 的 channel data 一併複製**（原始碼），所以有圖層的 24 MP PSD，parse 成本是「composite + 全部圖層」的檔案大小，不是只有 composite。
- 單執行緒；沒有 `Fast` 的 reduced decode。24 MP 首屏 decode（`from_bytes`＋`rgba()`）0.49–0.52 s，距 v1.1 的 1.5 s target 有餘裕；但這是 WSL 數字，不是 release gate（R12）。
- 量測程式：`.worktrees/_scratch/research-psd/harness/src/main.rs`；fixtures：同目錄 `fixtures/`。

---

## 3. 色深與色彩模式

### 3.1 Header 接受什麼

`FileHeaderSection::from_bytes` 只做欄位範圍檢查，**不檢查 color mode 與 depth 的組合**（[src/sections/file_header_section.rs L86–L140](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/file_header_section.rs#L86-L140)）：

- version 必須是 1；**PSB 的 2 直接回 `InvalidVersion`**。
- width／height 1..=30000（PSD 上限；PSB 的 300000 不支援）。
- depth 1／8／16／32 都接受（`PsdDepth` 四個 variant）。
- color mode 0／1／2／3／4／7／8／9 都接受（Bitmap／Grayscale／Indexed／RGB／CMYK／Multichannel／Duotone／Lab）。

真正解碼時：

- `ImageDataSection` 的 **raw** 分支只實作 `Eight` 與 `Sixteen`；`One`／`ThirtyTwo` 回 `ImageDataSectionError::UnsupportedDepth`（[image_data_section.rs L101–L117](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/image_data_section.rs#L101-L117)）。
- **RLE** 分支完全沒有 depth 檢查（同檔 L126–L200）→ 1／32-bit RLE 會被當成 8-bit 解，不報錯。
- `generate_rgba` 只認「channel 0=R、1=G、2=B、3=A」；沒有 CMYK→RGB、沒有 Lab→RGB、沒有 Indexed palette lookup。`ColorMode::Grayscale` 只影響 `green()` 回 `None`（[psd_channel.rs L36–L84](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/psd_channel.rs#L36-L84)、[lib.rs L298–L305](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/lib.rs#L298-L305)）。

### 3.2 實測矩陣（8×8 synthetic fixtures）

| 來源 | `from_bytes` | `rgba()` | 實測輸出 | 判讀 |
|---|---|---|---|---|
| RGB 8-bit 3ch raw／RLE | ok | ok | `[10,20,30,255]` | ✅ 可用 |
| RGB 8-bit 4ch，alpha=0 | ok | ok | `[0,0,0,0]` | ✅ alpha 有讀；全透明可偵測 |
| Grayscale 8-bit 1ch | ok | ok | R=G=B=gray, A=255 | ✅ 灰階可用 |
| Grayscale 8-bit 2ch（gray+alpha） | ok | ok | alpha 恆 255 | ⚠️ 第 2 通道被忽略（alpha 只在 `channel_count == 4` 時取） |
| Grayscale 16-bit 1ch | ok | ok | 0x8000 → 128 | ⚠️ 只取高位元組，可看但降 8-bit |
| Grayscale 16-bit 2ch | ok | ok | alpha 恆 255 | ⚠️ 第 2 通道被忽略 |
| **RGB 16-bit raw** | ok | **panic** | `index out of bounds: len 256, index 257`（8×8） | ❌ 不可用；issue #57 在 6016×4016 同樣 panic（len 96,641,024、index 96,641,025） |
| **RGB 16-bit RLE** | ok | ok（錯） | 4×1 紅通道輸入 `[0x1122,0x3344,0x5566,0x7788]`，輸出 R=`[0x11,0x22,0x33,0x44]` | ❌ 每個 16-bit sample 的兩個 byte 被寫到兩個相鄰 pixel；不報錯 |
| **CMYK 8-bit** | ok | ok（錯） | C=255,M=0,Y=0,K=128 → `[255,0,0,128]` | ❌ C/M/Y/K 被當成 R/G/B/**A**；K 變成透明度 |
| **Indexed 8-bit** | ok | ok（錯） | palette index 1（紅）→ `[1,1,1,255]` | ❌ color mode data／palette 完全沒讀；index 被複製成灰 |
| Lab 8-bit | ok | ok（錯） | L/a/b 當 R/G/B | ❌ 無色彩轉換 |
| depth 1 raw（任何 color mode） | `ImageError(UnsupportedDepth)` | — | — | ✅ 有明確錯誤（但 RLE depth 1 不檢查） |
| 32-bit raw | `ImageError(UnsupportedDepth)` | — | — | ✅ 有明確錯誤（但 32-bit RLE 不檢查） |
| RGB 8-bit 5+ 通道 | ok | ok（部分） | 5 通道 fixture（第 4 通道 = 0）→ `[10,20,30,255]` | ⚠️ 只取前 3 個通道；第 4／5… 通道全丟。alpha 只在 `channel_count == 4` 時才有 |

**結論**：對檢視器而言，唯一可以「不猜、不轉換、不 panic」的組合是 **PSD v1、RGB、8-bit、3 或 4 通道、raw 或 RLE、有 composite**。其餘一律應在 viewer 的 preflight 就回 `Unsupported`，不要讓 crate 有機會產錯圖或 panic。

> 灰階（Grayscale 8-bit）技術上可解，但 2 通道的 alpha 會被忽略；v1.1 建議只收 RGB8（見 §8.2）。

---

## 4. 格式變體與失敗模式

### 4.1 PSB

- 檔案 header 的 version 欄位必須是 1；PSB 是 2。`psd` 0.3.5 在 `FileHeaderSection` 直接回 `HeaderError(InvalidVersion)`，**不會誤把 PSB 當 PSD 解**（實測 `.psb` fixture）。
- 原始碼也明寫「We do not currently support PSB」（[src/lib.rs L60–L66](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/lib.rs#L60-L66)）；issue #2 從 2019 開到現在。
- Adobe 規格：PSD 每邊上限 30,000；PSB 上限 300,000，version 2（[Adobe PSD spec](https://web.archive.org/web/20261202135504/https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/)）。
- **建議**：viewer 在 preflight 看到 version 2 → `Unsupported { format: Psd, detail: "PSB" }`，不是 `Corrupt`（檔案沒壞，只是不支援）。

### 4.2 Layer-only／無 composite

這是本票最需要講清楚的一點：**`psd` 0.3.5 沒有「無 composite」的錯誤分類**，三種輸入會得到三種不同結果：

| 輸入 | `from_bytes` | `rgba()` | 備註 |
|---|---|---|---|
| 檔案在 layer/mask section 後就結束（沒有 image data） | **panic**：`range end index 2 out of range for slice of length 0` | — | 實測 38-byte fixture；`read_u16` 對空 slice 取 [0..2] |
| image data section 存在但 0 byte（compression 0） | ok | **opaque black**（`[0,0,0,255]`） | 實測 40-byte 8×8；3 通道無 alpha → alpha 補 255 |
| image data 存在、4 通道但全 0 | ok | **全透明**（`[0,0,0,0]`） | §4.7 的「結果全透明」可偵測 |

「Maximize Compatibility 關閉」的 PSD 可能是第一或第二種（依寫入器而定）：Adobe 的說明是 Always「Saves a composite (flattened) image along with the layers」、Never「Saves only a layered image」（[Adobe Photoshop 參考手冊](https://help.adobe.com/archive/en/photoshop/cc/2013/photoshop_reference.pdf)），第三方（Capture One、Skala Preview）也回報會得到全白預覽。**可靠訊號是 image resource 1057（Version Info）的 `hasRealMergedData` 位元**：Adobe 規格定義為「4 bytes version, 1 byte hasRealMergedData, ...」，`psd` 0.3.5 把整個 resource section 跳過。→ **viewer 必須自己掃 resource block；只看像素是分不出「合法的全黑圖」與「缺失的 composite」的。**

### 4.3 壓縮

- composite：raw（0）與 RLE（1）有實作；**ZIP without prediction（2）／ZIP with prediction（3）直接 `unimplemented!()` panic**（[image_data_section.rs L202–L209](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/image_data_section.rs#L202-L209)）。實測 140-byte 的 ZIP fixture 在 `from_bytes` 就 panic。
- **圖層**：raw／RLE 有實作；ZIP 圖層同樣 `unimplemented!("Zip compression currently unsupported")`（[layer_and_mask_information_section/mod.rs L267–L291](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/layer_and_mask_information_section/mod.rs#L267-L291)）。issue #68 的案例是 Pixel Studio Pro 產生的 PSD：composite 可能沒問題，但只要有一個 ZIP 圖層，`from_bytes` 就 panic，整個檔案開不了。
- **RLE 的 row byte counts 被跳過**：parser 只把每個 scanline 的 2-byte count 加總，不驗證；RLE 解壓時也不比對 row 邊界，malformed 檔案可能 slice panic 或產生錯位。這一點在 issue #70 的 crafted-PSD DoS 之外，是另一個「不要信任輸入」的理由。

### 4.4 超大檔與記憶體放大

- header 允許 30000×30000（900 MP）；`rgba()` 無條件 `vec![0; 4*w*h]`，沒有 `ResourceLimit` 概念。
- 實測：**40-byte** 的 10000×10000、image data 只有 `00 00` 的檔案 → `rgba()` 配置 **400,000,000 bytes**，峰值 RSS 393 MB，耗時 560 ms。30000×30000 就是 3.6 GB，會 OOM。
- 額外成本：
  - 輸入 bytes（viewer 自己讀進來的 `Vec<u8>`）；
  - `from_bytes` 複製 composite channel data（raw 24 MP = 72 MB；RLE 約 1.13 MB）；
  - `from_bytes` 複製**所有圖層**的 channel data（沒有 skip 選項）；
  - `rgba()` 的 4×w×h；
  - `flatten_layers_rgba()` 另有 `Vec::with_capacity(4*w*h)` 加 renderer 的 per-layer 快取（如果誤用）。
- **建議**：viewer 先讀 26-byte header + 各 section 長度，算 `est = file_len + layer_mask_len + image_data_len + 4*w*h`（input ＋ 兩份複製 ＋ output）；超過 v1 的 1.5 GB decoded 預算就回 `ResourceLimit { limit: "PSD decode memory", actual: est }`。這比單純的 375 MP 上限更貼近實際，因為圖層 section 可能比像素還大。

### 4.5 損壞與惡意輸入

- `MajorSections::from_bytes` 直接用檔案裡的 section length 切 slice，沒有對剩餘長度做 bounds check（[sections/mod.rs L96–L104](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/mod.rs#L96-L104)）；issue #70 的 54-byte PoC 就是這樣 panic（DoS），修補 PR #71 尚未 merge。
- image resources section 有 `assert_eq!(cursor.position(), length + 4)`（[image_resources_section.rs L64](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/image_resources_section.rs#L64)），且對未知 slice 版本用 `unimplemented!()`；malformed resources 也會 panic。
- 目前**沒有已發布的 RustSec advisory**，只有 open 的草稿 PR #2985。也就是說：不是「已知 CVE 可以等修」，而是「已知會 panic，還沒修、也還沒公告」。
- **建議**：PSD decode 一律在 `catch_unwind` 內（`AssertUnwindSafe`），panic 映射成 `Corrupt`（已知的 layer ZIP 例外見 §8.2；若 preflight 已判定是 ZIP／PSB 等已知不支援，則在 preflight 就回 `Unsupported`，不要進 crate）。

---

## 5. 中繼資料（ICC／EXIF／XMP／thumbnail）

Adobe 規格定義的 image resource IDs（[Adobe PSD spec](https://web.archive.org/web/20261202135504/https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/)）：

| ID | 內容 | `psd` 0.3.5 是否暴露 |
|---:|---|---|
| 1036 | Thumbnail（format 1 = JPEG、0 = raw；含 width／height／widthbytes／size／bpp／planes） | ❌ 只跳過 |
| 1039 | ICC Profile（raw ICC bytes） | ❌ 只跳過 |
| 1057 | Version Info（version、`hasRealMergedData`、writer／reader、file version） | ❌ 只跳過 |
| 1058 | EXIF data 1 | ❌ 只跳過 |
| 1060 | XMP metadata（XML） | ❌ 只跳過 |
| 1050 | Slices | ✅ 唯一有暴露的 `ImageResource::Slices` |

- `ImageResource` enum 只有 `Slices` 一個 variant（[image_resource.rs L6–L8](https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/image_resources_section/image_resource.rs#L6-L8)）；`resources()` 回 `&Vec<ImageResource>`，沒有 raw bytes、沒有 id。
- 實測：帶 ICC 1039（128 bytes）＋EXIF 1058＋thumbnail 1036 的 8×8 PSD，`resources().len() == 0`。**ICC／EXIF／thumbnail 全部拿不到。**
- **誰提供？**
  - `psd` 0.3.5：不提供。
  - `ag-psd` 0.3.0：提供 XMP、thumbnail（含 JPEG 解碼）；**不提供 ICC（只有 1041 `iccUntaggedProfile` bool）與 EXIF**。
  - `zune-psd` 0.5.1：不提供任何 metadata（README 明寫不處理 metadata）。
  - 要 ICC：得自己 walk image resources（跟 1057 的 preflight 共用程式），把 1039 的 bytes 放進 `SourceMeta.icc_profile`。成本很低（resource block 只是 `8BIM + id + pascal name + length + data`），但 v1.1 的 ICC 是 v2 範圍（§4.4 HDR／ICC），**工程判斷：v1.1 回 `None` 即可**；若 D1 想先保存，preflight 順手拿 1039 也不難。
- **Orientation**：PSD composite 是 Photoshop 已轉正後的像素；EXIF 1058 不是拿來轉正 PSD 的。`SourceMeta.orientation` 應固定 `Normal`。`frame_count = 1`、`Still`、`editable = false`。

---

## 6. 縮圖

- `rgba()` 沒有參數，**只能全解**；`RenderRequest.max_dimension` 對 PSD 沒有作用（crate 不接收）。24 MP 全解（parse＋`rgba()`）0.49–0.52 s，再加 resize／pyramid／上傳。
- 檔內有 1036 thumbnail（常見 160×120 或 256×256 JPEG；Adobe 規格允許 JPEG 或 raw），但 `psd` 0.3.5 不暴露；要嘛自寫 resource parser + 用現有 JPEG decoder 解，要嘛放棄。
- 1036 不保證存在：Maximize Compatibility 關閉、或 Photoshop 的「Image Previews → Never Save」都會讓 thumbnail 缺席；thumbnail 也可能過期（存檔後沒更新）。**工程判斷**：v1.1 不要為 PSD 做「只解縮圖」的快路徑；直接全解 composite 再 resize 最簡單、與其他格式同一條路。
- 成本上限：v1 的「縮圖未命中 ≤300 ms（24 MP JPEG）」是 JPEG 的數字，不該直接套到 PSD。PSD 24 MP 全解約 0.5 s＋resize，**建議 PSD 縮圖預算放寬到 ≤1 s（或沿用 1.5 s 首屏 target），並在 decode lane 背景做**；若 D3 堅持 300 ms，就得做 1036 parser（且要處理缺席／過期），不建議在 v1.1 增加這個複雜度。

---

## 7. 替代品

| 方案 | 版本／日期 | Composite 能力 | 缺口 | 授權／依賴 | 結論 |
|---|---|---|---|---|---|
| **`psd`** | 0.3.5／2024-01-04 | RGB8 raw/RLE；`rgba()` 直接給 RGBA8 | 無 PSB；無 ICC／EXIF／thumbnail；CMYK／Indexed／Lab 錯；16-bit RGB panic；ZIP panic；無記憶體上限 | MIT/Apache；只依賴 thiserror 1 | **v1.1 維持** |
| `psd` master | `28357a2`／2025-01-30 | 同上＋layer visibility fix | 沒有 release；其餘同上 | 同上 | 不值得用 git dep（只多一個 fix） |
| `mdegans/psd`（PR #67 branch） | 2026-02-19 | 0.3.5＋ICC 1039＋16-bit OOB 修補 | PR 未 merge、未 release；仍是別人的 fork | MIT/Apache | 不建議當 release 依賴；可參考其 diff |
| **`zune-psd`** | 0.5.1／2026-01-24 | 只讀 composite；RGB／Grayscale／CMYK；8／16-bit；raw／RLE | 不回 RGBA（回 interleaved channel bytes）；CMYK 不轉 RGB；alpha 只按 channel 數推測（4ch = RGBA）；無 layers／metadata；PSB／Indexed／Lab／Bitmap／ZIP 拒絕；16-bit `decode()` 有 byte-order 疑慮（原始碼 `to_ne_bytes` 後 `from_be_bytes`，未實測） | MIT OR Apache OR Zlib；只依賴 zune-core | 不是 drop-in；若 `psd` 真的壞掉，是第二選擇 |
| **`ag-psd`** | 0.3.0／2026-09-06 | 讀 PSD **與 PSB**；Bitmap／Grayscale／RGB／Indexed；8／16／32-bit 降 8-bit；raw／RLE／**ZIP**；bounded memory（預設 2 GiB）；thumbnail／XMP | 拒絕 CMYK／Lab；**無 ICC／EXIF**；API 大、f64 模型；README 自述「vibe-coded port」、未逐行人工稽核；0.3.0 很新 | MIT；依賴 flate2 | 若 v2 要 PSB 可再評估；v1.1 不換 |
| `rawpsd` | 0.2.2／2025-05-11 | 只給 layer records／metadata，**沒有 composite API** | 8-bit RGB／CMYK／Gray；無 PSB；要自己 decode | CC0 | 不適合檢視器 |
| `psd_sdk`（C++） | rolling | 完整 PSD／PSB parser | C++／FFI，非純 Rust | BSD-2 | 只當 reference，違反 T1 |

**判讀**：`psd` 0.3.5 雖然停滯，但它的「只做 composite、依賴極少、API 小」正好符合 T1 的需求；其他 crate 要嘛更窄（zune-psd）、要嘛更寬但更不成熟（ag-psd）。**沒有值得在 v1.1 換的選項。** 若 R2 真的爆掉，最務實的 fallback 是**自己寫一個 composite-only parser**（header＋section walk＋1057／1039＋raw／RLE，約 300–500 行），而不是引入另一個 0.3.0 的 crate；`filmcraft` 的 [craft-psd 實作](https://github.com/storytold/filmcraft/blob/77adc30a756bea17441199caff45a24415ba9753/crates/media/src/still/psd.rs) 與 `zune-psd` 都可當參考（`craft-psd` 不在 crates.io）。

---

## 8. 建議（給 D1 的可貼規格參數）

### 8.1 Build／feature

- `psd = { version = "=0.3.5", optional = true }`；`feature psd` 預設開，T1、純 Rust、無系統依賴、component 名稱 `PSD`、stage hint `v1.1`。
- 精確 pin `=0.3.5`（crate 停滯，不要讓 `cargo update` 拉到不存在的 0.3.6；也不要改 git dep）。
- 新依賴只有 `psd` 本身；`thiserror` 1 已經在 lock（calloop／wayland 用），不會多一份。編譯成本：實測 harness 從零建置 29 s（含 thiserror／syn 等），增量只有 `psd` 一個小 crate。授權 MIT OR Apache-2.0，符合 T1。

### 8.2 v1.1 支援矩陣（delta 到 §4.2／§4.7）

**接受**：
- PSD version 1；color mode 3（RGB）；depth 8；channels 3 或 4；compression 0（raw）或 1（RLE）；有 composite。
- 輸出 `Frame`：RGBA8、`orientation = Normal`、`icc_profile = None`、`delay = None`、`frame_count = 1`、`Capabilities { scalable_render: false, animation: false, multi_page: false, editable: false }`。
- `Fast` 與 `Full` 相同：都解完整 composite；文件化「PSD 的 `Fast` 等於 `Full`」（與 §4.7 其他格式一致）。
- 縮圖：解完整 composite 後 resize，走一般縮圖快取。

**拒絕（`Unsupported { format: Psd, detail }`）**：
- PSB（version 2）→ detail `"PSB 不支援"`。
- color mode 0／1／2／4／7／8／9（Bitmap／Grayscale／Indexed／CMYK／Multichannel／Duotone／Lab）。Grayscale 8-bit 雖然能解，但 2 通道的 alpha 會被忽略（回 opaque），**工程判斷：一併拒絕，避免「半對」**。
- depth 1／16／32。
- compression 2／3（ZIP）。
- channel count > 4（避免第 4 通道是 alpha 還是 spot 的歧義）。
- 圖層 ZIP：preflight 偵測不到時，`catch_unwind` 後回 `Unsupported { detail: "ZIP-compressed layers" }` 或 `Corrupt` 由 D1 決定；**建議 `Unsupported`**，因為檔案本身合法。

**`Corrupt`**：
- header／section 長度越界、檔案截斷、image data 不存在或太短（raw：`< 2 + w*h*channels`；RLE：`< 2 + channels*h*2 + 1`）、1057 `hasRealMergedData == 0`（1057 缺席時只能靠長度與像素判斷）、解碼後 alpha 全 0（§4.7 的「全透明」）、crate panic 且不屬於上述已知不支援。

**`ResourceLimit`**：
- `width * height > 375_000_000`（沿用 v1 的 `MAX_PIXELS`）。
- `est = file_len + layer_mask_len + image_data_len + 4*w*h > 1.5 GB`（見 8.4）。

### 8.3 Preflight（必須，在 `Psd::from_bytes` 之前）

建議寫在 viewer 的 `decode/psd.rs`，只讀 bytes、不進 crate：

1. 讀 26-byte header：`8BPS`、version==1（否則 Unsupported PSB）、width／height 1..=30000、depth==8、mode==3、channels 3..=4。
2. 依序讀 color mode／image resources／layer-mask 的 4-byte length，做 bounds check；compression u16 ∈ {0,1}（否則 `Unsupported` ZIP）；再驗證 image data 的最小長度：raw 需 `>= 2 + w*h*channels`，RLE 需 `>= 2 + channels*h*2 + 1`，不足 → `Corrupt`（這一步就擋掉 40-byte 空 composite 的 400 MB 放大）。
3. 在 image resources 內找 **1057**：version 4 bytes 後的 `hasRealMergedData` 為 0 → `Corrupt { detail: "PSD 沒有 composite（Maximize Compatibility 關閉）" }`。順手可抓 1039 ICC bytes（若 D1 要）。
4. `w*h > 375 MP` → `ResourceLimit`；`est > 1.5 GB` → `ResourceLimit { limit: "PSD decode memory", actual: est }`。
5. 通過後才 `catch_unwind(|| Psd::from_bytes(&bytes))`，再 `catch_unwind(|| psd.rgba())`；panic → `Corrupt`（log payload）。
6. `rgba()` 後檢查 `v.len() == 4*w*h` 與 alpha 全 0（可抽樣或全掃；24 MP 全掃 96 MB 很快，但可只在有 alpha 通道時做）。

> 這一步會把實測到的三種 panic（截斷、ZIP、16-bit RGB）全部擋在 crate 外；剩下的 layer ZIP 由 `catch_unwind` 接住。

### 8.4 記憶體預算

- `rgba()` 固定 `4*w*h`；`from_bytes` 另外複製 composite＋所有圖層的 channel bytes。
- 用檔案裡的 section length 估：`est = file_len + layer_mask_len + image_data_len + 4*w*h`。這是 input ＋ `from_bytes` 複製 ＋ `rgba()` 輸出的上限，比「只看像素」準。
- v1 的 decoded 上限 1.5 GB；超過回 `ResourceLimit`。24 MP 的 est：raw ≈ 72 MB（input）＋72 MB（copy）＋96 MB（output）＝240 MB；RLE ≈ 1 MB＋1 MB＋96 MB＝98 MB。都遠低於上限；風險在「大圖＋多圖層」。

### 8.5 §4.7 限制文字草案（可直接貼）

> - PSD：只讀檔內 composite（`Psd::rgba()`），**不**用 `flatten_layers_rgba()`；blend mode／adjustment layer／layer effect 不渲染。只支援 PSD v1、RGB 8-bit、3／4 通道、raw／RLE；PSB、CMYK、Lab、Indexed、Grayscale、16／32-bit、ZIP、spot channel（>4 通道）→ `Unsupported`。無 composite（image resource 1057 `hasRealMergedData=0`）或結果全透明 → `Corrupt`。>375 MP 或估算 decode 記憶體 >1.5 GB → `ResourceLimit`。ICC／EXIF／XMP／thumbnail 不讀；`icc_profile = None`、`orientation = Normal`，假設 sRGB。`Fast` 等於 `Full`（全解 composite）。crate 對 ZIP／16-bit RGB／malformed 輸入會 panic，adapter 以 `catch_unwind` 隔離。

### 8.6 Fixtures／DoD（給 v1.1 驗收）

| Fixture | 預期 |
|---|---|
| RGB8 raw 8×8、RGB8 RLE 8×8 | 可看，像素正確 |
| RGB8 4ch alpha（含全透明） | 可看；全透明 → `Corrupt` |
| CMYK8、Indexed8、Lab8、Grayscale16、RGB16 raw | `Unsupported`（preflight，不進 crate） |
| PSB、ZIP composite、ZIP layer | `Unsupported`（PSB／composite ZIP preflight；layer ZIP 由 catch_unwind） |
| 無 image data／截斷檔 | `Corrupt`（preflight） |
| 1057 `hasRealMergedData=0` | `Corrupt`（preflight） |
| 40-byte 10000×10000 空 composite | `Corrupt`（raw 長度不足；不可配置 400 MB） |
| 30000×30000 的假 RLE（檔案很小） | `ResourceLimit`（4×w×h = 3.6 GB > 1.5 GB） |
| 24 MP RLE | 首屏 ≤1.5 s；decode 約 0.5 s（WSL 參考） |

Fixture 全部可用合成檔（本票的 `make_fixtures.py` 即是），不需要真實 Photoshop 檔；若要驗證 1057 的實際 Photoshop 行為，再另外找一個「Maximize Compatibility 關閉」的樣本（見 §9）。

---

## 9. 未驗證／待補（誠實清單）

1. **沒有真實 Photoshop 產生的 PSD fixture**。所有行為都用合成檔驗證；「Maximize Compatibility 關閉」時 Photoshop 寫出的 1057 值與 image data 內容，我只有 Adobe 規格＋第三方回報，沒有實檔。
2. **24 MP 數字是單次量測**（WSL2、release、page cache 熱），不是 release gate；沒有量多圖層 PSD 的 parse 成本（原始碼顯示會複製所有圖層，但沒有實測）。
3. **layer ZIP 的 preflight 沒有實作**；目前靠 `catch_unwind`。要不要為了更準的錯誤分類去掃 layer records，留給 D1。
4. **`zune-psd` 16-bit `decode()` 的 byte-order 疑慮**只來自原始碼（`to_ne_bytes` 後 `from_be_bytes`），沒有實測。
5. **`ag-psd` 0.3.0 沒有用真實檔案測過**；能力來自 README 與原始碼。它的「bounded memory／2 GiB」與 thumbnail 解碼品質未驗。
6. **ICC 1039 的實際內容與 Photoshop 是否預設寫入**未驗證；v1.1 建議不回 ICC，所以不阻塞。
7. **thumbnail 的實際尺寸／是否存在**未驗證；Adobe 規格只說格式，沒保證一定存在。
8. **`psd` master 的 PR #67／#69 品質**沒有 review；即使 merge，也還要有 release 才能用。
9. **RustSec advisory 尚未發布**（草稿 PR open）；發布後風險編號與敘述要更新 §7.1 R2。

---

## 10. 來源

**crates.io／docs.rs**
- `psd` metadata：<https://crates.io/api/v1/crates/psd>、<https://crates.io/crates/psd>
- API：<https://docs.rs/psd/0.3.5/psd/struct.Psd.html>
- `zune-psd`：<https://crates.io/crates/zune-psd>、<https://github.com/etemesi254/zune-image/tree/dev/crates/zune-psd>
- `ag-psd`：<https://crates.io/crates/ag-psd>、<https://github.com/Vasyanator/ag-psd-rs>
- `rawpsd`：<https://crates.io/crates/rawpsd>、<https://github.com/wareya/rawpsd-rs>

**`psd` 原始碼（0.3.5，SHA `b3b01f0d`）**
- `from_bytes`／`rgba`／`flatten_layers_rgba`／`resources`：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/lib.rs#L86-L282>
- Header 檢查與 `PsdDepth`／`ColorMode`：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/file_header_section.rs#L86-L282>
- Composite 解析／depth／ZIP panic：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/image_data_section.rs#L101-L209>
- RGBA 生成／RLE：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/psd_channel.rs#L36-L196>
- Section 切法與 slice panic：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/mod.rs#L59-L104>
- Image resources（只留 Slices／assert）：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/image_resources_section.rs#L48-L64>
- Layer ZIP panic：<https://github.com/chinedufn/psd/blob/b3b01f0d8c86d4a1f202f5fae0a57587fac15037/src/sections/layer_and_mask_information_section/mod.rs#L267-L291>

**GitHub issue／PR**
- PSB：#2 <https://github.com/chinedufn/psd/issues/2>
- 16-bit panic：#57 <https://github.com/chinedufn/psd/issues/57>
- ZIP：#68 <https://github.com/chinedufn/psd/issues/68>、PR #69 <https://github.com/chinedufn/psd/pull/69>
- crafted PSD DoS：#70 <https://github.com/chinedufn/psd/issues/70>、PR #71 <https://github.com/chinedufn/psd/pull/71>
- ICC＋16-bit 修補：PR #67 <https://github.com/chinedufn/psd/pull/67>
- 支援矩陣討論：#14 <https://github.com/chinedufn/psd/issues/14>
- RustSec 草稿：<https://github.com/rustsec/advisory-db/pull/2985>

**Adobe 規格**
- Adobe Photoshop File Formats Specification（Wayback 2026-12-02 快照；adobe.com 對非瀏覽器請求回 Access Denied）：<https://web.archive.org/web/20261202135504/https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/>
- Maximize Compatibility 說明（Adobe Photoshop 參考手冊，archive PDF）：<https://help.adobe.com/archive/en/photoshop/cc/2013/photoshop_reference.pdf>
- ICC／EXIF／XMP／thumbnail resource IDs 見上規格；`hasRealMergedData` 在 1057 條目。

**量測產物**
- 產生器：`.worktrees/_scratch/research-psd/make_fixtures.py`
- 量測程式：`.worktrees/_scratch/research-psd/harness/src/main.rs`
- Fixtures：`.worktrees/_scratch/research-psd/fixtures/`
