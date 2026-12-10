# SVG 整合邊界（resvg／usvg 0.51）

> 對應 issue：[kotone-mygo/image-viewer#17](https://github.com/kotone-mygo/image-viewer/issues/17)（地圖 [#11](https://github.com/kotone-mygo/image-viewer/issues/11)）
> 調查日期：**2026-12-10**。版本號、API 簽名與所有量測均為當日實際查詢 crates.io／docs.rs／解開的 crate 原始碼與本機執行結果，非憑記憶。
> 方法：只採用 primary sources（crates.io registry API、`static.crates.io` 下載的 `.crate` 原始碼、docs.rs）＋一支小程式對 0.51.0 實跑。凡屬工程判斷而非查證事實，會明確標示「工程判斷」。

---

## 0. TL;DR

1. **API 形狀變了**：0.51 的 `resvg::render(tree, transform, &mut PixmapMut)` 已沒有舊版的 `fit_to`／backend 參數；尺寸、DPI、字型全部在 `usvg::Options` 與 `usvg::Resolvers`，render 階段只吃一個 `tiny_skia::Transform`。
2. **`tree.size()` 就是「宣告尺寸」（CSS px @ 96 dpi）**。`scale = 1.0` 即 §5.4 的 **Actual Size**（1 SVG px = 1 裝置 px）；**Fit** 就是 `scale = min(view.w/w, view.h/h)`。pixmap 尺寸 = `ceil(size × scale)`。`viewBox`／`preserveAspectRatio` 已在 `usvg` 內摺進 root transform，外面不必再算一次。
3. **`max_dimension` 對 SVG 是必要的煞車，不是提示**：v1 的 `frame()` 呼叫端目前一律傳 `None`（`src/app/engine.rs` 三處）；若 decoder 照 `tree.size()` 直接配置，一個 `width="100000"` 的 SVG 會嘗試配置 40 GB，而實測 `Pixmap::new(100000,100000)` **直接 abort 行程**（不是回 `None`）。必須先夾尺寸再配置。
4. **外部 `<image href>` 預設會讀本機檔案**（`ImageHrefResolver::default_string_resolver` 把 href 當路徑 `std::fs::read`）。必須覆寫成一律回 `None`；`data:` URL 可保留。這不是網路請求，是任意檔案讀取。
5. **`Resolvers::default()` 沒有任何字型**（`font: &NoFonts`）→ 所有 `<text>` 靜默不畫。要用 `FontdbResolver`：嵌入 Noto TC（1.87 MB，5,604 碼位）＋系統字型，**lazy** 載入（無 text 的 SVG 付 0 ms；嵌入字型 0.1–0.9 ms；系統掃描 3 ms 熱／52 ms 冷）。
6. **`svgz` 沒有解壓上限**：`usvg::decompress_svgz` 是無界 `read_to_end`，實測 65 KB → 67 MB／45 ms（1027×）。必須自己先驗 gzip 大小、用自己的上限解壓後再 `Tree::from_str`。
7. **XML entity 是安全可用的**：`allow_dtd: true`，但外部實體不解（`SYSTEM file://` → `UnknownEntityReference`），內部實體展開有 roxmltree 的 loop detector（深度 10、單次引用 255）→ billion laughs 會變 `EntityReferenceLoop`，不是 OOM。
8. **功能邊界**：script／SMIL／CSS animation／`a`／`view`／`cursor`／`foreignObject` 都不執行也不顯示（不報錯）；CSS 只有 `simplecss` 等級（class/id selector、`!important` 可，`@media`／`@font-face` 忽略）；filter（含 CSS `filter:` 簡寫）、clipPath、mask、pattern、marker、`use`、nested `<svg>`、`switch` 都支援。
9. **效能**：24 MP 典型圖形 **30–450 ms**（形狀越多越慢）、1000 段文字 165 ms、40 個模糊矩形 50–79 ms；病態 filter 最慢 1.19 s（全畫布 turbulence）。256 px 縮圖 **0.04–14 ms**。512² tile 1.4–4.5 ms，且**與整張渲染逐像素相同**（含 blur），所以 Actual Size 可用向量 tile。
10. **錯誤分類**：`NotAnUtf8Str`／`ParsingFailed(_)`／`MalformedGZip`／`InvalidSize` → `Corrupt`；1,000,000 元素與深度上限**是 `ParsingFailed(NodesLimitReached)`**（`usvg::Error::ElementsLimitReached` 在 0.51 從未被建構，別 match 它）；自訂 byte 上限 → `ResourceLimit`；**缺字型／缺字元／不支援特性都不算錯**（與 §4.7 一致）。

---

## 1. 版本與依賴快照（2026-12-10 查詢）

| Crate | 最新版 | 發布日 | License | 備註 |
| --- | --- | --- | --- | --- |
| `resvg` | **0.51.0** | 2026-12-07 | Apache-2.0 OR MIT | `rust-version = 1.89.0`、edition 2024 |
| `usvg` | **0.51.0** | 2026-12-07 | Apache-2.0 OR MIT | 與 resvg 同 repo、同版號 |
| `tiny-skia` | 0.12.0 | 2026-02-02 | **BSD-3-Clause** | renderer；`simd` 預設開 |
| `fontdb` | 0.24.0 | 2026-07-29 | MIT | |
| `filtra` | 0.1.1 | 2026-12-06 | Apache-2.0 OR MIT | SVG filter 實作（resvg 宣告 `0.1.0`，resolve 到 0.1.1） |
| `roxmltree` | 0.21.2 | 2026-10-24 | MIT OR Apache-2.0 | XML |
| `harfrust` | 0.16.2 | 2026-11-27 | MIT | shaping（usvg 宣告 `0.16.1`） |
| `skrifa` | 0.50.0 | 2026-11-10 | MIT OR Apache-2.0 | glyph outline |
| `flate2` | 1.1.11 | 2026-11-06 | MIT OR Apache-2.0 | usvg 用 `rust_backend`（**無 zlib C 依賴**） |

實際 resolve 的圖（`cargo build --release` 成功）：**79 個 package（含量測 harness）、零 `-sys`／`cc`／`pkg-config`**。`fontconfig-parser 0.5.9` 是純 Rust 的 fontconfig **設定檔解析器**，不是 link libfontconfig → **T0 成立**（Windows 上 fontconfig feature 是 unix-only，走 `SYSTEMROOT\Fonts`）。

usvg 0.51 相關 feature（取自 `Cargo.toml`）：

```
default = ["svgz", "text", "system-fonts", "memmap-fonts", "writer"]
text    = ["harfrust", "skrifa", "unicode-bidi", "unicode-script", "unicode-vo", "writer"]
system-fonts = ["fontdb", "fontdb/fs", "fontdb/fontconfig"]
resvg 另有 raster-images（預設開）= ["gif", "image-webp", "zune-jpeg"] → SVG 內嵌點陣圖可解
```

`resvg` 的預設 feature 就是上面四項再加上 `raster-images`；全部純 Rust（`gif`／`image-webp`／`zune-jpeg` 與 v1 用的 `image` 同家族），維持 T0。

---

## 2. API 實況（0.51）

```rust
// resvg 0.51：render 只吃 transform，沒有 options/backend
pub fn render(tree: &usvg::Tree, transform: tiny_skia::Transform, pixmap: &mut tiny_skia::PixmapMut);
pub fn render_node(node: &usvg::Node, transform: tiny_skia::Transform, pixmap: &mut tiny_skia::PixmapMut) -> Option<()>;
```

```rust
// usvg 0.51：解析期的全部旋鈕
pub struct Options {
    pub resources_dir: Option<PathBuf>,   // None
    pub dpi: f32,                         // 96.0
    pub font_family: String,              // "Times New Roman"
    pub font_size: f32,                   // 12.0
    pub languages: Vec<String>,           // ["en"]
    pub shape_rendering: ShapeRendering,  // GeometricPrecision
    pub text_rendering: TextRendering,    // OptimizeLegibility
    pub image_rendering: ImageRendering,  // OptimizeQuality
    pub default_size: Size,               // 100x100
    pub style_sheet: Option<String>,      // None（可注入 CSS）
    pub max_depth: u32,                   // 1024
}

pub struct Resolvers<'a> {
    pub image_href: ImageHrefResolver<'a>,
    #[cfg(feature = "text")] pub font: &'a dyn FontResolver,
}
// Default for Resolvers = NoFonts（不回任何字型）+ 預設 image resolver（會讀本機檔案）

impl Tree {
    pub fn from_data(data: &[u8], opt: &Options, resolvers: &Resolvers) -> Result<Tree, Error>; // 自動認 gzip
    pub fn from_str(text: &str, opt: &Options, resolvers: &Resolvers) -> Result<Tree, Error>;
    pub fn from_data_nested(...) // 外部 href 一律忽略（usvg 內部給 <image> 用）
    pub fn size(&self) -> Size;    // 「Size of an image that should be created to fit the SVG」
    pub fn root(&self) -> &Group;
}
```

**來源**：[`resvg` lib.rs](https://docs.rs/resvg/0.51.0/src/resvg/lib.rs.html)、[`usvg::Options` 原始碼](https://docs.rs/usvg/0.51.0/src/usvg/parser/options.rs.html)、[`usvg::Tree` 原始碼](https://docs.rs/usvg/0.51.0/src/usvg/parser/mod.rs.html)。實測 `from_data`／`from_str` 都可用；`.svgz` 靠 `from_data` 的 `1f 8b` magic 分支。

---

## 3. 尺寸：viewBox／width／height／preserveAspectRatio

### 3.1 `usvg` 的解析規則（`resolve_svg_size`，逐條對照原始碼）

| 輸入 | `tree.size()` | 實測 |
| --- | --- | --- |
| `width="600" height="400"` | 600×400 | ✅ |
| 只有 `viewBox="0 0 600 400"` | 600×400（viewBox 寬高） | ✅ |
| `viewBox` + 只有 `width="300"` | 300×200（另一邊由 viewBox 比例推） | ✅ |
| `viewBox` + 只有 `height="200"` | 300×200 | ✅ |
| `viewBox` + `width="100%" height="100%"` | viewBox 尺寸（600×400） | ✅ |
| `viewBox` + `width="50%"` | 300×200 | ✅ |
| 無 width／height／viewBox | **內容 bbox**（例：rect 10,20 120×80 → 130×100） | ✅ |
| `width="210mm" height="297mm"`（dpi 96） | 793.70×1122.52 | ✅ |
| `width="0"` 或 `height="-5"` | **`Error::InvalidSize`** | ✅ |
| `viewBox="0 0 0 100"`（viewBox 無效） | viewBox 被丟棄，改走「無 viewBox」路徑（本例 content bbox 剛好 100×100） | ✅（不是錯誤） |
| `<svg/>` 空檔 | 100×100（`default_size`） | ✅ |
| 根不是 `<svg>`（例如 HTML） | `ParsingFailed(NoRootNode)` | ✅ |

規則摘要（原始碼 [`parser/converter.rs` `resolve_svg_size`](https://docs.rs/usvg/0.51.0/src/usvg/parser/converter.rs.html)）：

1. `width`／`height` 預設 `100%`。
2. **有 viewBox**：`w = viewBox.w × width%`（若 width 是百分比）或 `convert_user_length(width)`；高度同理；若 width／height **恰好只給一個**，另一邊由 viewBox 比例補。`Size::from_wh` 失敗（≤0 或非有限）→ `InvalidSize`。
3. **無 viewBox 且有百分比**：百分比套 `Options::default_size`（100×100），並在轉換後把 `tree.size()` 換成內容 `abs_bounding_box` 的 `(right, bottom)`。
4. **無 viewBox 且無數字**：`width`／`height` 直接當 px（預設 100）。

### 3.2 `preserveAspectRatio` 在哪裡

在 **root transform**，不在我們的座標換算裡（`ViewBox::to_transform`）。實測 `viewBox="0 0 100 100"`、`width="200" height="100"`：

| pAR | `tree.size()` | 內容 bbox | 意義 |
| --- | --- | --- | --- |
| `xMidYMid meet` | 200×100 | `50,0 100×100` | 左右留白（letterbox） |
| `xMidYMid slice` | 200×100 | `0,-50 200×200` | 上下裁掉 |
| `none` | 200×100 | `0,0 200×100` | 拉伸 |
| `xMinYMin meet` | 200×100 | `0,0 100×100` | 靠左上 |

→ 結論：**pixmap 永遠是 `tree.size() × scale`，不要自己算 letterbox**。`resvg::render` 的 `transform` 是純縮放（`Transform::from_scale(scale, scale)`）；若用非等比縮放，會與 pAR 打架。

### 3.3 Fit／Actual Size 要 render 多大

`usvg` 的尺寸單位是 **CSS px，1 px = 1/96 in**（`dpi` 只影響 `mm`／`cm`／`in`／`pt`／`pc` 換算，實測 `width="1in"` 在 dpi 96 → 96、72 → 72、300 → 300）。所以：

- **Actual Size（100%）**：`scale = 1.0`，pixmap = `ceil(tree.size())`。就是 §5.4 的「1 影像 px = 1 裝置 px」；viewer 的 `target = display × zoom` 一律是**物理 px**（Fit 的 `fit_zoom` 已乘 `ppp`；Actual Size 的 `zoom = 1.0` 就是 1 影像 px = 1 物理 px），SVG 不需要另做 DPI 縮放。
- **Fit**：`scale = min(target.w / w, target.h / h)`，`target` 是 viewer 算好的物理 px 目標（與 JPEG／PNG 同一條路）。
- **Zoom 5%–1600%**：`scale = zoom`；任何比例都直接重算 pixmap，不需要二段式縮放。
- **`max_dimension` 的語意（建議）**：viewer 傳 `max_dimension = max(target.w, target.h)`；decoder 用
  `scale = max_dimension / max(w, h)`（**不夾 1.0**：小 SVG 在 Fit 時就該用向量重繪到視窗大小，這正是 `scalable_render` 的價值），
  `pixmap = ceil(w×scale) × ceil(h×scale)`，再夾 `SVG_MAX_SIDE`／`SVG_MAX_PIXELS`（§6.4）。
  **傳 `None` 時**照 `scale = 1.0`（Actual Size），同樣套硬上限，否則 100000 px 的 SVG 會 abort（見 §6）。
- `max_dimension` 與 `dpi` 無關：前者是「輸出點陣上限」，後者是「文件單位換算」，兩條正交的軸。

> 工程判斷：`DecodeQuality::Fast` 對 SVG 沒有意義——SVG 沒有「先粗解再細解」的來源，成本只取決於目標像素數。`Fast`／`Full` 都渲染到請求尺寸即可；縮圖直接 render 256 px，不要先 render 大圖再縮。

---

## 4. 字型

### 4.1 機制

- `usvg::FontdbResolver`（`src/text/fontdb.rs`）是 `FontResolver` 的實作，**lazy**：`FontdbResolver::new(closure)` 在「第一次真的需要字型」時才執行 closure；`FontdbResolver::system()` = `Database::new() + load_system_fonts()`。`Default` = 空 db。
- `select_font`：把 SVG 的 `font-family` 清單轉成 `fontdb::Family`，**最後追加 `Serif` 當預設**，再 `db.query()`。
- `select_fallback(c, font, used)`：線性掃 `db.faces()`，對每個 face 開檔做 `has_char(c)`（原始碼有 TODO 說這很貴），挑第一個「風格相近且含該字元」的。
- **text 在解析期就轉成 path**（`text::convert` → `layout::layout_text` → `flatten`），render 不再碰字型；解析後的 `Tree` 持有實際用到的 `FontData`（`Arc`，memmap 時不複製）。所以「縮放／平移重繪」不會重新 shape。
- 沒有 font resolver 時：`layout_text` 回 `None` → 整個 `<text>` 被丟掉，**不報錯**（實測 ink = 0）。

### 4.2 本專案的嵌入字型

`assets/fonts/NotoSansTC-subset.ttf` 實測：

| 屬性 | 值 |
| --- | --- |
| 大小 | 1,874,044 bytes |
| 格式 | TrueType `glyf`（17 tables）、`cmap` format 4 |
| 碼位數 | **5,604**（ASCII + 常用 CJK；`中文測試` 有、`龘`／`鿿` 沒有） |
| family（name ID 1／16） | `Noto Sans TC Thin`／`Noto Sans TC` |
| OS/2 usWeightClass | 400（Normal） |
| License | OFL（`assets/fonts/OFL.txt`） |
| `load_font_data` 成本 | **0.1–0.9 ms** |

### 4.3 實測行為

| 情境 | resolver | 結果 |
| --- | --- | --- |
| 無 resolver | `Resolvers::default()` | **0 ink**（整段文字消失，無錯誤） |
| 嵌入字型、`font-family="Noto Sans TC"` | 只有嵌入字型的 db | 4,781 ink ✅ |
| 嵌入字型、Latin `Hello` | 同上 | 2,279 ink ✅ |
| `font-family="NoSuchFamily"` | 嵌入＋系統 | 4,343 ink（fallback 掃到系統字型）✅ |
| `font-family="serif"` + CJK | 嵌入＋系統 | 4,343 ink ✅ |
| 嵌入字型缺字（`龘`），只有嵌入 | 嵌入 | **0 ink**（該字元直接不畫） |
| 同上，但有系統字型 | 嵌入＋系統 | 2,044 ink（系統字型有） |
| emoji 😀 | 嵌入＋系統 | 1,201 ink（沒有彩色 emoji 字型；畫出的可能是替代字形或豆腐框，未逐字確認） |

**成本**（同一台機器，字型檔已在 page cache）：

| 動作 | 冷 | 熱 |
| --- | --- | --- |
| `load_system_fonts()`（本機 59 faces／34 families） | 51.9 ms | **1.7–3.5 ms** |
| `load_font_data(Noto TC subset)` | 0.9 ms | 0.1–0.8 ms |
| 第一次含 text 的 parse（lazy 觸發，含上述兩者） | 12.6 ms（系統冷） | 1.7 ms（系統熱）；嵌入字型單獨 0.9 ms |

> fontdb 官方文件自述：1906 faces 熱碟 20 ms、冷碟 860 ms；本機字型少，所以只有 1.7–3.5／52 ms。這台機器的 `fc-list` 有 140 筆（含 style），fontdb 只算 59 faces。

### 4.4 建議設定

```rust
static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
    usvg::FontdbResolver::new(|| {
        let mut db = fontdb::Database::new();
        db.load_font_data(NOTO_TC_SUBSET.to_vec()); // 先載入 → 當 CJK fallback 的第一順位
        db.load_system_fonts();                     // 後載入 → 同名 family 的系統版本不會蓋掉嵌入的
        db
    })
});

let mut opts = usvg::Options::default();
opts.dpi = 96.0;
opts.font_family = "Noto Sans TC".to_owned(); // 取代 "Times New Roman"：無 font-family 的文字也可讀
opts.languages = vec!["zh-TW".into(), "en".into()]; // 只影響 systemLanguage switch
```

- 放在全域 `LazyLock`：`FontdbResolver` 是 `Send + Sync` 且內部 `LazyLock`，可跨 thread／跨檔案共用，**只付一次**載入成本。
- 順序很重要：`select_fallback` 依 `db.faces()` 順序掃，嵌入字型先載入 → 缺 CJK 時優先落到 Noto TC，而不是系統的 Noto CJK（若安裝）。這不會犧牲罕見字：實測「嵌入字型缺 `龘`、但有系統字型」時仍由系統字型補上（per-character fallback 有效）。
- `memmap-fonts` 預設開，`load()` 走 `Source::SharedFile` → 系統字型不複製進 heap。
- **缺字型可接受**（§4.7）：不要把它變成錯誤，也不要為了缺字跳出對話框；文件在 spec 寫「以系統字型 fallback，仍缺則該字元不繪製」。

---

## 5. 功能邊界（實測，100×100 畫布）

| 特性 | 結果 | 證據 |
| --- | --- | --- |
| 基本形狀／path／transform | ✅ | ink 10000 |
| linearGradient／gradient fill | ✅ | 24 MP 全畫布漸層 125–222 ms |
| `<style>` class selector | ✅ | 中心像素 `(0,204,0)` |
| `!important` | ✅ | 蓋過 presentation attribute |
| `@media` | **忽略**（退回 presentation attr） | 中心像素 `(255,0,0)` |
| `@font-face` | **忽略**（不載入外部字型） | 不影響繪製 |
| filter（`feGaussianBlur`） | ✅ | 2.09 ms @100×100 |
| CSS `style="filter:blur(4px)"` | ✅ | 0.89 ms |
| clipPath／mask／pattern／marker | ✅ | ink 5132／5000／2500／94 |
| `use`（含 `href` 不帶 xlink） | ✅ | ink 400（x=10,y=10 的 20×20） |
| 遞迴 `use` | ✅ 不無限遞迴（內容被移除） | ink 0 |
| nested `<svg>` | ✅ | ink 2500 |
| `switch`／`systemLanguage` | ✅ | 依 `Options::languages` |
| `<script>` | **不執行、不顯示**（無錯誤） | 其餘內容正常 |
| `onload=`／`onclick=` | **忽略**（無事件） | 正常繪製 |
| SMIL `<animate>` | **忽略**（只畫靜態值） | 正常繪製 |
| CSS `@keyframes`／`animation` | **忽略** | 正常繪製 |
| `a`／`view`／`cursor` | 忽略 | 正常繪製 |
| `foreignObject` | **不繪製**（ink 0） | 空白 |
| 外部 `<image href="…">` | **預設會讀本機檔案**（見 §6） | 存在檔 → 進 tree；不存在 → 跳過 |
| `data:` URL 內嵌圖 | ✅（PNG／JPEG／GIF／WebP／SVG；`raster-images`） | 5.6 MB data URL parse 17.5 ms |
| 座標 `1e30`／`NaN`／`Inf` | 靜默丟棄該段（ink 0，無錯誤） | — |
| 100k 段 path | ✅ | parse+render 13.3 ms |

CSS 支援度與官方文件一致：`usvg` 自述「CSS will be applied／CSS support is minimal」。**要明確關掉的只有外部資源**（§6.1），其餘「不支援」都是靜默忽略，符合 static subset 的預期，不需要額外擋。

---

## 6. 安全

### 6.1 外部 `<image href>` = 本機任意檔案讀取（必須關）

`ImageHrefResolver::default_string_resolver()` 的實作是：`opts.get_abs_path(href)` → `path.exists()` → `std::fs::read(&path)`。`resources_dir: None` 時相對路徑**相對行程 CWD**。實測 `href=` 指向一個存在的 PNG（絕對路徑）→ 進 tree（`images_in_tree=1`）；`href="/etc/passwd"` 會讀檔後因 magic 不符而跳過（資料沒進樹，但**已經讀了**）。

建議（與 usvg 內部 `from_data_nested` 同樣做法）：

```rust
let deny_files = usvg::ImageHrefResolver {
    resolve_data: usvg::ImageHrefResolver::default_data_resolver(), // data: URL 保留
    resolve_string: Box::new(|_, _, _| None),                        // 檔案／URL 一律不讀
};
```

`data:` URL 仍受檔案大小上限保護（base64 解碼在 `data-url` crate，無上限，但輸入就是 SVG 檔本身）。

### 6.2 XML／DTD／entity

`Tree::from_str` 用 `roxmltree::ParsingOptions { allow_dtd: true }`。實測：

| 輸入 | 結果 |
| --- | --- |
| 內部實體 `<!ENTITY e "hello">` | ✅ 正常展開 |
| 外部實體 `<!ENTITY x SYSTEM "file:///etc/hostname">` + `&x;` | `ParsingFailed(UnknownEntityReference("x"))` → **不會讀檔** |
| billion laughs（3 層、9 層） | `ParsingFailed(EntityReferenceLoop)` |
| 未定義實體 `&nope;` | `ParsingFailed(UnknownEntityReference)` |
| 外部 DTD `<!DOCTYPE svg SYSTEM "file:///etc/hostname">` | ✅ 解析成功，**不 fetch** |
| 未知 token／未閉合／空檔 | `UnknownToken`／`UnclosedRootNode`／`NoRootNode` |
| 非 UTF-8 | `NotAnUtf8Str` |
| 巢狀深度 1023／2000 | ✅／`ParsingFailed(NodesLimitReached)`（`max_depth` 1024） |

roxmltree 的 loop detector 限制（原始碼註解）：**entity 深度 10、每個引用最多 255 次展開**，超過即錯誤。所以 XML 炸彈是「解析失敗」，不是記憶體爆掉。`allow_dtd: true` 是必要的（否則含 DOCTYPE 的檔會 `DtdDetected`）。

### 6.3 `svgz` 解壓上限（usvg 沒有，必須自己做）

`usvg::decompress_svgz` 就是 `GzDecoder::read_to_end` 進一個 `Vec`，**無上限**。實測 65,319 bytes → 67,108,976 bytes（1027×）／45.4 ms。1 MB 的惡意 gz 可以輕鬆換到 ~1 GB heap。

建議：

```rust
const SVG_MAX_FILE:    u64 = 16 << 20;  // .svg
const SVGZ_MAX_GZIP:   u64 =  4 << 20;  // .svgz 壓縮後
const SVGZ_MAX_PLAIN:  u64 = 64 << 20;  // 解壓後

fn read_svg(path) -> Result<Vec<u8>, ViewerError> {
    let len = metadata.len();
    if !is_gzip(path) && len > SVG_MAX_FILE { return Err(ResourceLimit { limit: "svg bytes", actual: len }); }
    if is_gzip(path) {
        if len > SVGZ_MAX_GZIP { return Err(ResourceLimit { limit: "svgz gzip bytes", actual: len }); }
        let mut out = Vec::new();
        GzDecoder::new(File::open(path)?).take(SVGZ_MAX_PLAIN + 1).read_to_end(&mut out)?;
        if out.len() as u64 > SVGZ_MAX_PLAIN { return Err(ResourceLimit { limit: "svgz decoded bytes", actual: out.len() as u64 }); }
        Ok(out)
    } else { Ok(fs::read(path)?) }
}
// 之後一律 Tree::from_str(str::from_utf8(&data)?, &opts, &resolvers)
```

（要不要把 `.svgz` 當 `.svg` 處理由 registry 決定；v1 的 `Format::Svg` 已含 `svg`/`svgz` 副檔名，magic 對 gzip 不會認出 SVG，所以**靠副檔名 + gzip magic 兩個條件**判斷。）

### 6.4 超大 viewBox／Pixmap OOM（最危險的一條）

`tiny_skia::Pixmap::new(w, h) -> Option<Pixmap>` 的 `Option` **只擋整數溢位**（`width × 4` 要放進 `i32`、`height × row_bytes` 要放進 `usize`），**不擋記憶體不足**。實測：

| 呼叫 | 結果 |
| --- | --- |
| `Pixmap::new(6000, 4000)` | `Some`（96 MB） |
| `Pixmap::new(20000, 20000)` | `Some`（1.6 GB，虛擬配置成功） |
| `Pixmap::new(100000, 100000)` | **行程 abort**（`memory allocation of 40000000000 bytes failed`） |
| `Pixmap::new(4294967295, 1)` | `None`（`width × 4` 溢位 `i32`） |
| `Pixmap::new(536870912, 1)` | `None`（同上） |

也就是說：**`width="100000"` 的 SVG 若照 `tree.size()` 配置，會把整個 app 殺掉**，不是回錯誤。這正是 `max_dimension` 必須是硬上限的原因。建議在 decoder 內夾：

```rust
const SVG_MAX_SIDE:   u32 = 16_384;   // 與 wgpu max_texture_dimension_2d 同級（v1 renderer 已查裝置上限）
const SVG_MAX_PIXELS: u64 = 64 << 20; // 256 MB RGBA，仍在 1.5 GB decode budget 內

let scale = /* min(1.0, max_dimension / max(w,h)) 或 fit scale */;
let (pw, ph) = (ceil(w * scale), ceil(h * scale));
if pw > SVG_MAX_SIDE || ph > SVG_MAX_SIDE || pw as u64 * ph as u64 > SVG_MAX_PIXELS {
    // 再降 scale，或走 tile 路徑；不要呼叫 Pixmap::new
}
```

宣告尺寸本身不用拒絕（Fit 只畫 viewport 大小），但 `SourceMeta::size` 要是 `ceil(tree.size())`，且 `tree.size()` 為 0 → `Corrupt`（`InvalidSize` 已在解析期擋掉）。

### 6.5 其他資源上限

| 項目 | 內建上限 | 來源 |
| --- | --- | --- |
| XML 元素數 | **1,000,000** → `ParsingFailed(NodesLimitReached)`（`roxmltree::Error::NodesLimitReached`；usvg 的 `ElementsLimitReached` 從未被建構） | `usvg/src/parser/svgtree/parse.rs:380` |
| 巢狀深度 | **1024** → 同上（同一個錯誤） | `svgtree/parse.rs:183`、`Options::max_depth` |
| entity 展開 | 深度 10／255 refs → `EntityReferenceLoop` | roxmltree `LoopDetector` |
| `svgz` 解壓 | **無**（§6.3） | `decompress_svgz` |
| `data:` base64 | 無（受檔案上限保護） | `data-url` crate |
| filter | **無**（見 7.3 的病態值） | filtra |
| pixmap 面積 | 無（見 §6.4） | tiny-skia |

實測 1.1 M 個 `<rect/>`（7 MB）→ `ParsingFailed(NodesLimitReached)` 在 122–278 ms 內回錯誤；但 roxmltree 會先把整份 XML 建成節點，**16 MiB 的檔案上限**下最壞（6 bytes 的 `<a/>`）可到 ~2.8 M 節點、數百 MB spike；實際 SVG 元素較長，16 MiB 大約 40 萬個元素。若想更保守，檔案上限用 8 MiB（工程判斷）。

---

## 7. 效能（WSL2／WSLg，release，單核 CPU 渲染）

> 這台機器沒有 GPU 也沒差（`tiny-skia` 是 CPU rasterizer、`filtra` 同）；resvg 是**單執行緒**，所以下面的數字是「一核」。**量測時其他 agent 在編譯**：同一支程式在 load average 9–10 時重跑，數字慢 3–5 倍（例：2500 形狀 24 MP 從 423 ms 變 2088 ms）。下表是 load < 1.3 的兩輪量測，**取範圍**：同一個 fixture 兩輪可以差到 2 倍（WSL 的 variance），所以只能當 regression baseline（與 spec §4.5 的立場一致），不要當 gate。

### 7.1 24 MP（6000×4000）渲染時間

| Fixture | parse | 24 MP | 6 MP | 0.5 MP | 256 px | 128 px |
| --- | --- | --- | --- | --- | --- | --- |
| 3 個形狀（大面積填色） | 0.10 ms | **31–37 ms** | 7.8–8.2 | 0.72–0.75 | 0.04–0.05 | 0.02 |
| 全畫布 linearGradient | 0.04–0.06 ms | **125–222 ms** | 25–43 | 2.0–4.2 | 0.19–0.33 | 0.05–0.08 |
| 40 個模糊矩形 | 0.13–0.21 ms | **50–79 ms** | 8.6–15.5 | 1.2–2.1 | 0.28–0.44 | 0.16–0.27 |
| 2000 rect + 500 circle（半透明、圓角） | 5.6–5.7 ms | **317–423 ms** | 105–187 | 21–31 | 9.4–13.6 | 6.8–10.1 |
| 500 條 40 段 polyline | 1.6–2.9 ms | **210–448 ms** | 40–85 | 12.6–25.6 | 5.4–9.5 | 3.6–6.4 |
| 1000 段中文 text（已 flatten） | 17.3–18.1 ms | **165–181 ms** | — | — | — | — |

→ 24 MP ≤1.5 s（§4.5 v1.1）**在典型圖形下有 3–50 倍餘裕**；成本主要跟「獨立填色物件數 × 面積」走，不是跟檔案大小走。

### 7.2 縮圖（256 px）

0.04–13.6 ms（同表）。parse 佔比大：2500 形狀 5.6 ms、50k 矩形（2 MB）46–98 ms。→ §4.3 的「未命中 ≤300 ms」輕鬆達成。同一棵 `Tree` 連 render 20 次（256 px）：每次 8.9–18.9 ms（2500 形狀，兩輪），輸出**逐位元組相同**（`byte-identical=true`）→ 快取 key 可沿用 v1 的 `(path, mtime, size, px, schema)`。

### 7.3 病態 filter（24 MP，全畫布）

| Filter | 安靜一輪 | 高負載一輪 |
| --- | --- | --- |
| `feGaussianBlur stdDeviation=50` | 475 ms | 731 ms |
| `feGaussianBlur stdDeviation=200` | 424 ms | 784 ms |
| `feDropShadow stdDeviation=20` | 671 ms | 985 ms |
| `feTurbulence fractalNoise 0.8 / 4 octaves` | **1,192 ms** | 1,933 ms |
| `feTurbulence` + `feDisplacementMap scale=50` | 734 ms | 1,367 ms |
| `feImage href` 不存在 | 241 ms（畫不出東西） | 364 ms |

→ 全畫布 turbulence 1.2–1.9 s，**單一 filter 就可以吃掉整個 1.5 s 目標**。spec 的 v1.1 SVG 數字應寫成「**無 filter 的典型圖形**」；filter 只保證「畫得出來」，要可取消就得把 decode 丟到 worker（v1 已有 decode lane）。

### 7.4 Tile（Actual Size ≥100% 的路徑）

用平移／縮放的 root transform 只畫一個 512² 子區塊，**輸出與整張渲染逐像素相同**——連 blur 也一樣（`differing_channels=0, max_delta=0`）：

| 情境 | 一個 512² tile |
| --- | --- |
| 1000² 內容、100%、offset (300,300) | 與 full canvas 完全相同 |
| 1000² 內容、blur 20、同一位置 | 與 full canvas 完全相同 |
| 2500 形狀、100%、origin | 2.0–4.5 ms |
| 2500 形狀、100%、offset (2048,1024) | 2.1–3.3 ms |
| 2500 形狀、400% | 2.0–3.1 ms |
| 2500 形狀、1600% | 1.4–2.2 ms |

16 個 512² tile = 1.3–4.0 ms vs 一張 2048² = 6.3–14.9 ms（純向量 0.21–0.27×）；blur 內容則是 11.5–21.4 vs 16.7–24.9 ms（0.69–0.86×，filter 的臨時 buffer 以 tile 為單位）。→ **Actual Size 可以沿用 v1 的 512² tile 模型，每個 tile 直接向 resvg 要向量渲染**，不必先鋪一張大圖。

### 7.5 其他成本

| 項目 | 值 |
| --- | --- |
| parse 成本 | 約 **1–2 μs/元素**（50k rect 2 MB = 46–98 ms） |
| `pixmap.take_demultiplied()` 24 MP | **136 ms**（naive 迴圈 152 ms；load 高時 >1 s）→ 建議：先掃 alpha（一次 24 MP 掃描），全 255 就整段搬，否則才 demultiply |
| 記憶體 | 24 MP pixmap = 96 MB；`Frame` 再一份 96 MB；tile 512² = 1 MB |

---

## 8. 錯誤分類（`usvg::Error` → `ViewerError`）

`usvg::Error` 只有 6 個 variant（原始碼 [`parser/mod.rs`](https://docs.rs/usvg/0.51.0/src/usvg/parser/mod.rs.html)）：

```rust
pub enum Error {
    NotAnUtf8Str,              // 非 UTF-8
    SvgzFeatureNotEnabled,     // 沒開 svgz feature（我們會開，不會遇到）
    MalformedGZip,             // gzip 壞
    ElementsLimitReached,      // ★ 0.51 沒有任何地方建構它（元素上限走 ParsingFailed(NodesLimitReached)）
    InvalidSize,               // width/height ≤ 0 或三者皆缺
    ParsingFailed(roxmltree::Error),
}
```

> 實測更正：1,000,000 元素上限（`svgtree/parse.rs:380`）與 `max_depth`（同檔 `:183`）都回
> `roxmltree::Error::NodesLimitReached`，也就是 `usvg::Error::ParsingFailed(NodesLimitReached)`。
> 文件上掛在 `ElementsLimitReached` 的說明（「> 1_000_000 elements」）與程式不符，**不要 match 那個 variant**。

| 情況 | `usvg` 回 | 建議 `ViewerError` | 理由 |
| --- | --- | --- | --- |
| 檔案讀取失敗 | — | `Io` | 與 v1 一致 |
| 非 UTF-8 | `NotAnUtf8Str` | `Corrupt { detail }` | 檔案內容不是 SVG 文字 |
| XML 壞／根不是 svg／未閉合／未知實體／entity loop | `ParsingFailed(_)` | `Corrupt { detail }` | 保留 `Display` 字串（已是人話） |
| gzip 壞 | `MalformedGZip` | `Corrupt { detail: "malformed gzip" }` | |
| `width=0`／`height=-5`／無尺寸 | `InvalidSize` | `Corrupt { detail }` | 檔案本身無效，不是「不支援」 |
| >1,000,000 元素 | `ParsingFailed(NodesLimitReached)` | `ResourceLimit { limit: "svg elements", actual: 1_000_000 }` | 想給「資源上限」訊息就在 `Corrupt` 之前先 match `roxmltree::Error::NodesLimitReached`；不細分就變 `Corrupt` |
| 巢狀 >1024 | 同上（同一個 `NodesLimitReached`） | 同上 | 與元素數上限無法從錯誤值區分 |
| `.svgz` 超過 gzip／解壓上限 | —（我們自己擋） | `ResourceLimit { limit: "svgz bytes", actual }` | §6.3 |
| 缺字型／缺字元 | 無錯誤（不畫） | **不報錯** | §4.7「缺字型時 fallback 或空白」 |
| script／動畫／`foreignObject` 等不支援特性 | 無錯誤（忽略） | **不報錯** | static subset 的預期行為 |
| render 目標超過上限 | — | **不報錯**，夾 scale | 使用者只要看得到圖 |
| `Pixmap::new` 回 `None`（只會是溢位） | — | `Internal { detail }` | 正常路徑不該發生（先夾過） |

`Unsupported { format: Format::Svg, .. }` **不需要**：SVG 的「不支援」一律是靜默忽略，不是檔案層級的失敗。

---

## 9. 建議（給 D1 的可貼規格參數）

### 9.1 Feature／Tier

- **T0、無 feature、預設編入**：`resvg = "0.51"`（default features：`svgz`、`text`、`system-fonts`、`memmap-fonts`、`raster-images`）。純 Rust、Apache-2.0 OR MIT、無系統庫、無 `-sys`；唯一的「fontconfig」是純 Rust 的設定檔解析器。
- 不要關預設 feature：`raster-images` 關掉會讓內嵌 PNG／JPEG 的 SVG 破圖；`writer` 由 `text` 帶入、關不掉；`svgz`／`system-fonts` 我們都要。維持預設。
- `Capabilities { scalable_render: true, animation: false, multi_page: false, editable: false }`；`frame_count: 1`；§6.5.1 唯讀。
- **既有的管線缺口**（v1 現況，實測）：`scalable_render` 在 v1 **沒有任何 consumer**（所有 decoder 都是 `Capabilities::default()`），`frame()` 永遠收到 `max_dimension: None`。SVG 要能用，v1.1 必須：Fit／zoom 變更時帶 `max_dimension` 重呼叫 `frame()`（debounce 沿用 §5.4 的 100 ms），並讓 `select_level` 對 scalable source 直接選 level 0。

### 9.2 尺寸／RenderRequest 契約

```text
SourceMeta.size      = ceil(tree.size())            // CSS px @ dpi 96；orientation Normal；icc None
Actual Size          = scale 1.0 → pixmap = size     // 1 SVG px = 1 物理 px
Fit                  = scale = min(target.w/w, target.h/h)   // target 是物理 px
RenderRequest.max_dimension
                     = Some(max(target.w, target.h))  // 由 viewer 傳；Actual Size 時 target=(w,h) → max_dimension=max(w,h)
decoder              scale = max_dimension / max(w,h)      // 允許 >1.0：小 SVG 放大仍清晰
                     pixmap = ceil(w*scale) × ceil(h*scale)
                     再夾 SVG_MAX_SIDE = 16_384 px／邊、SVG_MAX_PIXELS = 64 MP／次
max_dimension = None scale = 1.0（Actual Size），同樣套上面兩個硬上限
```

- 渲染：`Pixmap::new(pw, ph)` → 可選 `pixmap.fill(bg)` → `resvg::render(&tree, Transform::from_scale(scale, scale), &mut pixmap.as_mut())` → `Frame { rgba8: pixmap.take_demultiplied(), .. }`。
- **不要**用非等比 `Transform`，也不要在外面算 `preserveAspectRatio`（usvg 已摺進 root transform）。
- Actual Size 超過 `SVG_MAX_PIXELS` 時，工程判斷二選一（留給 D1）：
  - (a) 夾 scale，讓 GPU 放大（簡單；100% 標籤不變、畫質變軟）；
  - (b) 沿用 512² tile，每個 tile 用平移 transform 直接向量渲染（實測 1.4–4.5 ms／tile、與整張逐像素相同；需要新的「向量 tile」介面）。
  建議 (b) 當 v1.1 DoD 的進階項、(a) 當 fallback；兩者都不該讓 24 MP 的 SVG 失敗。
- `DecodeQuality`：忽略（Fast／Full 同尺寸渲染）。

### 9.3 解析設定（固定值）

```text
Options.dpi            = 96.0        // 1 px = 1/96 in，瀏覽器一致
Options.font_family    = "Noto Sans TC"
Options.font_size      = 12.0（預設）
Options.languages      = ["zh-TW", "en"]
Options.default_size   = 100×100（預設）
Options.max_depth      = 1024（預設）
Options.style_sheet    = None
Options.resources_dir  = None（且 resolve_string 一律 None）
Resolvers.image_href   = data: 允許、檔案／URL 拒絕
Resolvers.font         = 全域 LazyLock<FontdbResolver>（嵌入 Noto TC + 系統字型）
```

### 9.4 限制（spec §4.7 的 v1.1 版）

| 限制 | 值／行為 |
| --- | --- |
| 靜態子集 | 動畫（SMIL／CSS）、script、事件不執行；只畫靜態狀態 |
| `a`／`view`／`cursor` | 忽略 |
| `foreignObject` | 不繪製 |
| CSS | `simplecss` 等級；`@media`／`@font-face` 忽略；無外部 CSS |
| 外部資源 | `<image>` 只允許 `data:`；檔案 href 一律忽略 |
| 字型 | 嵌入 Noto TC（5,604 碼位）＋系統字型；缺字 fallback，仍缺則不繪製，不報錯 |
| 檔案大小 | `.svg` ≤16 MiB；`.svgz` gzip ≤4 MiB、解壓 ≤64 MiB |
| 元素數 | 1,000,000（usvg 內建，超過 → `ResourceLimit`） |
| 單次 render | 邊長 ≤16,384 px、面積 ≤64 MP（超過夾 scale，不報錯） |
| 唯讀 | 無 Edit／Undo／Crop／Save As（§6.5.1） |

### 9.5 v1.1 DoD（可貼）

1. `.svg`／`.svgz` 可開、可看、可產生目錄縮圖（256 px WebP 快取沿用）；`Capabilities` 如上；唯讀。
2. Fit：視窗尺寸／縮放變更後以 `max_dimension` 重渲染，比例與狀態列一致；Actual Size：`scale 1.0`（1 SVG px = 1 物理 px，HiDPI 不另乘 `ppp`），超過 64 MP 依 9.2 夾住或走 tile。
3. 24 MP 典型圖形首屏 ≤1.5 s（目標；實測 30–450 ms；**含 filter 的病態檔不在此限**）；縮圖 ≤300 ms（實測 ≤14 ms）。
4. 壞檔（壞 XML／非 UTF-8／壞 gzip／`InvalidSize`）→ `Corrupt`＋可讀訊息；1M 元素（需先 match `NodesLimitReached`）與 byte 上限 → `ResourceLimit`；**不得 abort、不得留白**（`Pixmap` 先夾再配置）。
5. 外部 `<image href>` 不讀任何檔案（有測試：把 `/etc/passwd`、存在的 PNG 都指向，assert 沒進 tree）。
6. 缺字型／缺字元不報錯；嵌入字型存在時 CJK 可讀。
7. 縮圖與重複渲染穩定（同一棵 tree 兩次 render 逐位元組相同）。
8. Fixtures（自製、無授權問題）：基本形狀／漸層／文字（中英）／filter／clipPath+mask／大 viewBox／`preserveAspectRatio` 三態／svgz／壞 XML×2／entity 炸彈／`href` 檔案／100k 元素。

---

## 10. 未驗證／待確認

1. **Windows**：fontdb 走 `SYSTEMROOT\Fonts`（無 fontconfig），本機只有 WSL 可測 → 未驗證（ADR-0005 的 smoke 可補）。
2. **字形覆蓋率**我只量了 cmap 的 5,604 個碼位與幾個取樣字；實際專案若顯示罕見字（人名、古文）會空白，是否要換完整 Noto CJK 是產品決定。
3. **`@media`／`@font-face`／CSS selector 支援度**只測了 4 個案例，`simplecss` 的邊界沒有窮舉。
4. **filter 的病態成本**只量了 6 種；`filter` 的 `x/y/width/height` region 對成本的影響未測。
5. **16 MiB 檔案上限**下的最壞記憶體（roxmltree 全節點）沒精確量。
6. **二進位大小**增量未量（decoder-matrix 提到 `text` 約 +400 KiB 是上游說法，我沒有複驗）。
7. **tile 與 filter 的邊界**：測到 blur 在 tile 邊界逐像素相同（一次取樣），但 `feTile`／`feDisplacementMap` 在 tile 邊界的行為未測。
8. **效能數字受同機其他工作負載影響大**（load 9–10 時慢 3–5 倍）；正式 baseline 要用 `xtask bench` 在安靜的機器重跑。
9. **`svgz` 的真實檔案**沒測（只用自製 gzip）。
10. **`resvg` 0.50→0.51 的 breaking change** 沒逐條讀 changelog（我只驗了 0.51 的實際 API；若未來升版要注意 `render` 簽名）。

---

## 11. 量測方法與可重現性

- 量測程式：`.worktrees/_scratch/research-svg/harness`（`svgprobe`，`resvg =0.51.0`、`usvg =0.51.0`、`tiny-skia 0.12.0`、`fontdb 0.24.0`；**未進版控**）。子命令：`sizes`／`features`／`fonts`／`text`／`security`／`perf`／`tiles`／`heavy`／`misc`。
- 建置：`CARGO_HOME=.worktrees/_scratch/cargo-home CARGO_TARGET_DIR=.worktrees/_scratch/target-research-svg cargo build --release`（`[workspace]` 空表避免被根 workspace 吃掉）。
- 環境：Ubuntu 26.04／WSL2、rustc 1.100.1、12 核、`/dev/dri` 不存在（與 SVG 無關，tiny-skia 是 CPU）。
- 每輪量測都記錄 `/proc/loadavg`；本文表格取相對安靜的兩輪（load < 1.3）的範圍，並在 §7 註明高負載重跑的差異。

---

## 12. 來源

**版本／授權（crates.io API，2026-12-10）**
- <https://crates.io/api/v1/crates/resvg>、<https://crates.io/api/v1/crates/usvg>、<https://crates.io/api/v1/crates/tiny-skia>、<https://crates.io/api/v1/crates/fontdb>、<https://crates.io/api/v1/crates/filtra>、<https://crates.io/api/v1/crates/roxmltree>、<https://crates.io/api/v1/crates/harfrust>、<https://crates.io/api/v1/crates/skrifa>

**API 與原始碼（0.51.0）**
- `resvg::render`／`render_node`：<https://docs.rs/resvg/0.51.0/src/resvg/lib.rs.html>
- `usvg::Options`、`DEFAULT_MAX_DEPTH`、`Resolvers`、`NoFonts`：<https://docs.rs/usvg/0.51.0/src/usvg/parser/options.rs.html>
- `usvg::Error`、`Tree::from_data`／`from_str`、`decompress_svgz`：<https://docs.rs/usvg/0.51.0/src/usvg/parser/mod.rs.html>
- `resolve_svg_size`／`calculate_svg_bbox`／root transform：<https://docs.rs/usvg/0.51.0/src/usvg/parser/converter.rs.html>
- `ViewBox::to_transform`、`Size`：<https://docs.rs/usvg/0.51.0/src/usvg/tree/geom.rs.html>
- `ImageHrefResolver`（預設讀檔）：<https://docs.rs/usvg/0.51.0/src/usvg/parser/image.rs.html>
- `FontdbResolver`、`FontResolver`：<https://docs.rs/usvg/0.51.0/src/usvg/text/fontdb.rs.html>、<https://docs.rs/usvg/0.51.0/src/usvg/text/mod.rs.html>
- 1,000,000 元素上限：<https://docs.rs/usvg/0.51.0/src/usvg/parser/svgtree/parse.rs.html>
- `Pixmap`（`new`／`take_demultiplied`／尺寸驗證）：<https://docs.rs/tiny-skia/0.12.0/src/tiny_skia/pixmap.rs.html>
- roxmltree entity loop detector（深度 10／255 refs）：<https://docs.rs/roxmltree/0.21.2/src/roxmltree/parse.rs.html>
- `fontdb::Database`（`load_font_data`／`load_system_fonts`／效能說明）：<https://docs.rs/fontdb/0.24.0/fontdb/struct.Database.html>
- docs.rs 型別頁：<https://docs.rs/usvg/0.51.0/usvg/struct.Options.html>、<https://docs.rs/usvg/0.51.0/usvg/enum.Error.html>、<https://docs.rs/resvg/0.51.0/resvg/fn.render.html>

**上游文件**
- resvg README（static subset、無動畫、無原生 text、~1600 tests、純 Rust）：<https://github.com/linebender/resvg#svg-support>
- usvg crate 文件（CSS applied／CSS minimal／external images loaded）：<https://docs.rs/usvg/0.51.0/usvg/>
- fontdb README／lib.rs（memmap、系統字型掃描、不提供 fallback mechanism）：<https://github.com/RazrFalcon/fontdb>
- filtra（SVG filter 引擎）：<https://github.com/LaurenzV/filtra>

**本專案**
- 契約：`docs/spec/v1.md` §3.2（`RenderRequest.max_dimension`、`Capabilities.scalable_render`）、§4.2、§4.5、§4.7、§5.4、§6.5.1
- 既有實作：`src/core/types.rs`（`RenderRequest`）、`src/decode/mod.rs`（`check_size`／375 MP）、`src/app/viewer.rs`（`target`／`max_texture`／`UPLOAD_BUDGET`）、`src/render/mod.rs`（`Level`／`select_level`／512² tile）
- 字型資產：`assets/fonts/NotoSansTC-subset.ttf`（OFL）
- 同族研究：同目錄的 `decoder-matrix.md`（5.3 的初版 SVG 段落）
