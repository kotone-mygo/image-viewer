# 大圖渲染、縮圖快取與背景解碼

- 研究票：[#4](https://github.com/kotone-mygo/image-viewer/issues/4)（地圖 [#1](https://github.com/kotone-mygo/image-viewer/issues/1)）
- 分支：`research/large-image-pipeline`
- 日期：2026-12-08
- 版本基準：以下版本皆於 2026-12-08 以 crates.io API 查證，非憑記憶。

## 摘要（TL;DR）

1. **100MP 的圖不可能整張上傳。** 100MP（10000×10000）RGBA8 是 400 MB；wgpu 的 `Limits::default()` 把 `max_texture_dimension_2d` 定在 8192，eframe/egui-wgpu 建立的 device 也明確釘在 8192。所以 **tile 或降採樣是必要條件，不是優化**。
2. **egui 的 wgpu backend 沒有 mipmap。** `egui-wgpu` 建 texture 時固定 `mip_level_count: 1`；epaint 的 `mipmap_mode` 文件也說「目前只有 `egui_glow` 支援」。但這可以用「**選對 mip level，讓 GPU 永遠只放大、不縮小**」繞過：CPU 端先建 pyramid，選 level 讓 1 texel ≤ 1 螢幕像素，GPU 只做 ≤2× 的 magnify。這條規則讓架構 A 在 v1 就夠用。
3. **縮圖的關鍵不是 `thumbnail()`，是「不要解全圖」。** `jpeg-decoder` 的 `scale()` 支援 1/8、1/4、1/2、1 的 DCT scaling，可直接解出小圖；`image` 沒有暴露這個 API，但可以直接用 `jpeg-decoder`。100MP JPEG 的縮圖可以從 ~1 秒降到 ~50 ms 級（估計值，需實測）。
4. **縮圖快取格式選 WebP lossless。** `image` 的 WebP encoder 只支援 lossless（VP8L），好處是純 Rust、有 alpha；WebP lossless 一般比 PNG 小（Google 的比較：比 libpng 小 42%、比 ZopfliPNG 小 23%），但 `image` 的 encoder 並沒有達到 libwebp 的極限。cache key 用 `blake3(path + size + mtime + version)`。
5. **背景解碼用「專用 thread + generation 取消 + 有界 channel」，不要用 async。** rayon 沒有取消 API，tokio 的 `spawn_blocking` 預設 512 threads 且不可 abort；CPU-bound 解碼放進 tokio 只會多一層複雜度。取消只能在 stage 邊界做（decode 本身打不斷），所以 decode 一次只跑一個。
6. **EXIF orientation 不要套在整張圖上，折進 tile 座標就好。** `DynamicImage::apply_orientation` 對旋轉類會複製整張圖（文件明說），100MP 就是再多 400 MB。orientation 在管線中是「座標系轉換」，不是「像素操作」。
7. **ICC 不進 GPU。** WebGPU 規格明說 texture 不做 color management，`-srgb` 格式只有 gamma 編碼/解碼性質。ICC→sRGB 只能在 CPU 做，位置在 orientation 之後、resize 之前；v1 地圖已把色彩管理列為 out of scope，所以 v1 只留 hook。
8. **建議 v1 採架構 A**（egui 原生分塊 + CPU pyramid + 磁碟縮圖快取），資料模型預留架構 B（自訂 wgpu renderer）與 C（磁碟 pyramid）。升級到 B 的觸發條件是「100% 縮放時 pan 掉幀」；升級到 C 的觸發條件是「>500MP」或「重開大圖要秒開」。

---

## 1. 前提與約束

### 1.1 來自地圖的約束

地圖 [#1](https://github.com/kotone-mygo/image-viewer/issues/1) 的 Notes 直接影響這裡的選型：

- **核心格式純 Rust 內建**；PDF／影片／RAW 才允許外部工具或動態庫。→ 不能把 libvips、libwebp、ImageMagick 當核心解碼路徑。
- **v1 只假設 sRGB**；ICC／廣色域／HDR 是 out of scope。→ ICC 只需定義 hook，不必選定 CMS。
- 個人使用、Linux 優先、UI 繁中、設定持久化；縮圖磁碟快取的「位置、失效與清理」列在 Not yet specified，本文件提出建議值供規格採用。
- 這張地圖的終點是 `docs/spec/v1.md`，所以本文件給的是**可貼進規格的參數與資料流**，不是程式碼。

### 1.2 版本基準

| crate | 版本 | 在本管線的角色 | 來源 |
| --- | --- | --- | --- |
| `image` | 0.25.10 | 解碼抽象、`DynamicImage`、縮放、縮圖 encode | [crates.io](https://crates.io/crates/image) |
| `egui` / `eframe` / `egui-wgpu` | 0.38.0 | UI、texture 上傳、render callback | [crates.io](https://crates.io/crates/egui) |
| `wgpu` | 31.0.1（最新）；**egui-wgpu 0.38 相依 `^30.0`，實務上會用 30.0.2** | GPU 資源 | [crates.io](https://crates.io/crates/wgpu)、[egui-wgpu 相依](https://crates.io/api/v1/crates/egui-wgpu/0.38.0/dependencies) |
| `rayon` | 1.12.0 | CPU 平行化（pyramid、tile 切分） | [docs.rs](https://docs.rs/rayon/1.12.0/rayon/) |
| `crossbeam-channel` | 0.5.17 | 有界 channel、背壓（可選） | [docs.rs](https://docs.rs/crossbeam-channel/0.5.17/crossbeam_channel/fn.bounded.html) |
| `tokio` / `tokio-util` | 1.54.1 / 0.7.20 | 若走 async 才有用；本文件不建議 | [docs.rs](https://docs.rs/tokio/1.54.1/tokio/) |
| `lru` | 0.19.2 | VRAM／CPU tile LRU | [docs.rs](https://docs.rs/lru/0.19.2/lru/struct.LruCache.html) |
| `fast_image_resize` | 6.2.0 | SIMD 縮放（pyramid 主力） | [docs.rs](https://docs.rs/fast_image_resize/6.2.0/fast_image_resize/) |
| `jpeg-decoder` | 0.3.2 | JPEG DCT scaling（1/8…1/1） | [docs.rs](https://docs.rs/jpeg-decoder/0.3.2/jpeg_decoder/struct.Decoder.html) |
| `png` | 0.18.1 | row-by-row streaming decode | [docs.rs](https://docs.rs/png/0.18.1/png/struct.Reader.html) |
| `kamadak-exif` | 0.6.2 | EXIF（orientation 等） | [docs.rs](https://docs.rs/kamadak-exif/0.6.2/exif/) |
| `lcms2` | 6.3.0 | ICC→sRGB（v2 才需要） | [docs.rs](https://docs.rs/lcms2/6.3.0/lcms2/struct.Transform.html) |
| `blake3` | 1.8.9 | cache key | [docs.rs](https://docs.rs/blake3/1.8.9/blake3/) |
| `directories` | 6.0.0 | XDG cache 目錄 | [docs.rs](https://docs.rs/directories/6.0.0/directories/struct.ProjectDirs.html) |
| `image-webp` | 0.2.5 | WebP lossless encode（`image` 的 backend） | [docs.rs](https://docs.rs/image-webp/0.2.5/image_webp/) |

**重要版本陷阱**：`wgpu` 最新是 31.0.1，但 `egui-wgpu 0.38.0` 相依 `wgpu ^30.0`。架構 B 若要共用 eframe 的 `Device`/`Queue`，就**只能**用 wgpu 30.x，不能看 31 的文件照抄 API。

---

## 2. 數字先算清楚

| 像素數 | 例（寬×高） | RGB8 | RGBA8 | 最長邊 > 8192？ |
| --- | --- | --- | --- | --- |
| 24MP | 6000×4000 | 72 MB | 96 MB | 否 |
| 100MP | 10000×10000 | 300 MB | 400 MB | **是** |
| 150MP | 15000×10000 | 450 MB | 600 MB | **是** |
| 200MP | 16384×12288 | 600 MB | 800 MB | **是** |

- 完整 mip pyramid 只多 1/3 記憶體（1/4 + 1/16 + … = 1/3），但前提是**先有整張圖**。
- 100MP 的 RGBA8 是 400 MB；如果同時預載下一張，就是 800 MB。這還沒算 GPU。
- 所以 v1 需要一個**明確的像素數／記憶體上限**（建議 1.5 GB decoded bytes，約等於 350 MP RGBA8；超過就拒絕並顯示錯誤），而不是「盡量試」。

> 算術是本文的，不是來源；像素格式大小是定義。

---

## 3. 大圖渲染：生態現況與硬限制

### 3.1 WebGPU／wgpu 的硬限制

**（a）單張 texture 有上限。** `wgpu::Limits::default()` 的 `max_texture_dimension_2d` 是 8192；`downlevel_defaults()` 是 2048；`downlevel_webgl2_defaults()` 也是 2048（[wgpu 30.0.2 Limits](https://docs.rs/wgpu/30.0.2/wgpu/struct.Limits.html)；31.0.1 相同，見 [31.0.1 Limits](https://docs.rs/wgpu/31.0.1/wgpu/struct.Limits.html)）。WebGPU 規格也明文規定 texture 的 `size.width` / `size.height` 必須 ≤ `limits.maxTextureDimension2D`（[WebGPU spec, texture creation](https://www.w3.org/TR/webgpu/)）。

**（b）上限是「建立 device 時要求的」，不是「硬體給的」。** `DeviceDescriptor::required_limits` 的文件說：「The request will fail if the adapter cannot provide these limits. Exactly the specified limits, and no better or worse, will be allowed」（[docs.rs](https://docs.rs/wgpu/30.0.2/wgpu/type.DeviceDescriptor.html)）。也就是說，就算你的 GPU 支援 16384，只要 device 是用 8192 建的，就只准用 8192。

**（c）eframe 把 8192 釘死了。** `egui-wgpu` 建立 device 的程式碼是：

```rust
required_limits: wgpu::Limits {
    // When using a depth buffer, we have to be able to create a texture
    // large enough for the entire surface, and we want to support 4k+ displays.
    max_texture_dimension_2d: 8192,
    ..base_limits
},
```

（[egui-wgpu 0.38.0 setup.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/setup.rs)）`base_limits` 在非 GL backend 是 `Limits::default()`，GL backend 是 `downlevel_webgl2_defaults()`。所以 **eframe 應用程式的實務上限就是 8192**；要更高必須自訂 `device_descriptor`（eframe 的 `wgpu_options` 只在特定 feature gate 下公開，這點版本相關，見 [eframe epi.rs](https://github.com/emilk/egui/blob/0.38.0/crates/eframe/src/epi.rs)）。

**（d）沒有 VRAM 查詢 API。** `wgpu::AdapterInfo` 的欄位是 name、vendor、device、device_type、device_pci_bus_id、driver、driver_info、backend、subgroup 尺寸、`transient_saves_memory`、`limit_bucket`——沒有記憶體容量（[docs.rs](https://docs.rs/wgpu/30.0.2/wgpu/struct.AdapterInfo.html)）。`MemoryHints` 只是「提示」，文件明說「Some backends may ignore these hints」（[docs.rs](https://docs.rs/wgpu/30.0.2/wgpu/enum.MemoryHints.html)）。**VRAM 上限只能自己估、自己管。**

**（e）上傳不是免費的。** `Queue::write_texture` 的效能注意事項直接指向 `write_buffer`：資料會「immediately copied into staging memory」，而且「currently on native platforms… the staging memory will be a new allocation. This will then be released after the next submission finishes」，文件建議要避免短命配置就用 `StagingBelt` 或自建 mapped buffer（[docs.rs Queue](https://docs.rs/wgpu/30.0.2/wgpu/struct.Queue.html#method.write_texture)）。`StagingBelt` 只支援 buffer（`write_buffer` / `allocate`），**不支援 texture**（[docs.rs](https://docs.rs/wgpu/30.0.2/wgpu/util/struct.StagingBelt.html)）；所以要省配置，得自己開一個 `MAP_WRITE|COPY_SRC` 的 ring buffer，再 `copy_buffer_to_texture`。`copy_buffer_to_texture` 的 `bytesPerRow` 必須是 256 的倍數（[WebGPU spec, imageCopyBuffer](https://www.w3.org/TR/webgpu/)）——這直接推導出「**tile 寬度要是 64 的倍數**」（RGBA8 每像素 4 bytes）。

**（f）GPU 不做色彩管理。** WebGPU 規格明說：「GPUTexture s are not color managed. This includes `-srgb` formats… `-srgb` texture formats do have gamma-encoding/decoding properties」（[WebGPU spec, color spaces](https://www.w3.org/TR/webgpu/)）。所以 sRGB texture 只幫你套 sRGB 曲線，不會幫你套 ICC profile。

### 3.2 egui 的貼圖路徑（本節是選型的關鍵）

1. **egui 有一個「單邊上限」必須由整合層告知。** `RawInput::max_texture_side` 的文件說它是「Maximum size of one side of the font texture… The default is a very small (but very portable) 2048」（[docs.rs](https://docs.rs/egui/0.38.0/egui/struct.RawInput.html)）。也就是說，如果整合層沒設，egui 會以為上限是 2048。
2. **eframe 會設對。** `egui_wgpu::winit::Painter::max_texture_side()` 回傳 `device.limits().max_texture_dimension_2d`（[egui-wgpu winit.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/winit.rs)），eframe 把它傳進 `egui_winit`（[wgpu_integration.rs](https://github.com/emilk/egui/blob/0.38.0/crates/eframe/src/native/wgpu_integration.rs)）。所以 eframe 下這個值是 8192。
3. **超過上限只會被 `debug_assert!` 抓到。** `Context::load_texture` 會檢查 `image.width() <= max_texture_side && image.height() <= max_texture_side`，失敗是 `debug_assert!`（[context.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui/src/context.rs)）——release build 不會擋，然後在 renderer 端變成 wgpu validation error。**分塊的責任在應用程式，egui 不會幫你切。**
4. **egui-wgpu 沒有 mipmap。** 建立使用者 texture 時是 `mip_level_count: 1`、`format: Rgba8Unorm`（[renderer.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs)）。epaint 的 `TextureOptions::mipmap_mode` 文件更直接：「This may not be available on all backends (currently only `egui_glow`)」（[textures.rs](https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/textures.rs)）。
5. **egui 的 shader 假設貼圖是「gamma 編碼的 unorm」，自己轉線性。** `fs_main_linear_framebuffer` 的註解是「We expect “normal” textures that are NOT sRGB-aware」，然後 `linear_from_gamma_rgb` 手動轉（[egui.wgsl](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/egui.wgsl)）。此外它還會做 dithering，並且在 `predictable_texture_filtering` 模式下用 `textureLoad` 手動做 bilinear。
6. **每張 texture 至少一個 draw call。** `egui-wgpu` 對每個 `ClippedPrimitive` 做 `set_bind_group(1, bind_group)` + `draw_indexed`（[renderer.rs](https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs)）。分塊成 40 張 texture 就是 40 個 draw call；對桌面 GPU 不算什麼，但不是「自動合批」。
7. **`TextureHandle` drop 就會 free。** `impl Drop for TextureHandle` 呼叫 `tex_mngr.write().free(self.id)`（[texture_handle.rs](https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/texture_handle.rs)）。這讓「丟掉 tile」變成很自然的事。

**推論（本文的設計規則，不是來源）：** 因為 egui 不做 minification 的 mip 選擇，只要**由應用程式挑 level，使 level 的解析度 ≥ 畫面需要的解析度**，GPU 就永遠在放大（magnify），bilinear 放大不會有 aliasing，egui 沒有 mipmap 的缺點就被繞開了。這條規則取代了「在 GPU 上生成 mip」。

### 3.3 生態範例：Oculante

Oculante 是目前 Rust + egui 生態中最接近的成品（影像檢視器），值得看它「做了什麼」與「沒做什麼」：

- **快取是整張 `DynamicImage` 的 HashMap**，超過 `cache_size` 時線性掃描找 `created` 最舊的刪掉——不是真 LRU，也沒有記憶體 byte 預算（[cache.rs](https://github.com/woelper/oculante/blob/master/src/cache.rs)）。
- **縮圖是 120×90 PNG**，檔名是 `DefaultHasher(path)_filesize.png`；「thread pool」是用 `Mutex<usize>` 計數 + `sleep(100ms)` 輪詢，每張縮圖 `std::thread::spawn` 一個 OS thread，上限 4（[thumbnails.rs](https://github.com/woelper/oculante/blob/master/src/thumbnails.rs)）。cache key 只含 file size，**同 size 改內容會拿到舊縮圖**。
- 相依：`image 0.25.5`、`egui 0.31`、`fast_image_resize 5.1`（開 rayon）、`rayon 1.10`、`kamadak-exif 0.6`（[Cargo.toml](https://github.com/woelper/oculante/blob/master/Cargo.toml)）。
- **它沒有 tile、沒有 mip、沒有 VRAM 管理**：整張圖一個 texture，超過 8192 就爆。這正好是 v1 要避免的。

**可借鏡**：`fast_image_resize` + rayon 的路線、磁碟縮圖快取的基本形狀。
**要改進**：byte 預算 + 真 LRU、cache key 含 mtime、tile/mip、可取消的背景工作。

### 3.4 生態範例：libvips `dzsave`（概念參考，不是相依）

libvips 的 DeepZoom 輸出是這個問題的經典解法：`tile_size` 預設 256、`overlap`、`depth` 控制 pyramid 深度；文件說 deepzoom 預設產出「256×256 jpeg files for centre tiles, the most efficient size」（[libvips dzsave](https://www.libvips.org/API/current/method.Image.dzsave.html)）。libvips 是 C，**不能**當核心依賴（地圖約束），但「256/512 tile + 每層 1/2 的 pyramid + 只讀可見 tile」這個資料模型可以直接照抄。

### 3.5 生態範例：wgpu 官方 mipmap example

wgpu 官方範例 `examples/features/src/mipmap` 顯示 GPU mip 生成長什麼樣：`MIP_LEVEL_COUNT = 10`、`MIP_PASS_COUNT = MIP_LEVEL_COUNT - 1`，對 `target_mip in 1..mip_count` 每一層跑一個 render pass，用線性 sampler 取前一層（[mod.rs](https://github.com/gfx-rs/wgpu/blob/v31.0.1/examples/features/src/mipmap/mod.rs)、[blit.wgsl](https://github.com/gfx-rs/wgpu/blob/v31.0.1/examples/features/src/mipmap/blit.wgsl)）。**重點：WebGPU 沒有 `generateMipmaps()`；每一層都要自己寫**（此範例取自 31.0.1，30.x 的概念相同）。 這也說明「GPU mip 生成」不是免費的，而是 N−1 個 pass。

### 3.6 由此得出的設計規則

| # | 規則 | 依據 |
| --- | --- | --- |
| R1 | 單張 texture 邊長上限用 8192 設計；tile 邊長取 512（4 的倍數、64 的倍數、1 MB/tile） | 3.1(a)(b)(c)、3.1(e) |
| R2 | 不做 GPU mip；CPU 建 pyramid，選 level 使 GPU 只 magnify | 3.2(4)(5) |
| R3 | 上傳分批，每幀位元組預算 ≤ 16 MB；大量小上傳用自建 staging ring + `copy_buffer_to_texture` | 3.1(e) |
| R4 | VRAM 用「自己記帳 + LRU + 可見 tile pinned」管理，不查 API | 3.1(d) |
| R5 | texture 一律 `Rgba8Unorm`（與 egui 一致）、內容是 sRGB gamma bytes；若要 sRGB texture 格式，必須自己確認 shader 的色彩空間 | 3.2(5)、3.1(f) |
| R6 | tile 數量以「可見區域」為限，不要把所有 level 都上傳 | 3.2(6) |

---

## 4. 縮圖

### 4.1 `image` 的縮放：快，但有色差與 aliasing

- `DynamicImage::thumbnail` 用的是 `imageops::thumbnail`，原始碼註解說它「uses a fast integer algorithm where each source pixel contributes to exactly one target pixel. May give aliasing artifacts if new size is close to old size」，而且「all interpolation is performed linearly over the colour values. It will not take the pixel colour spaces into account」（[sample.rs](https://github.com/image-rs/image/blob/v0.25.10/src/imageops/sample.rs)、[docs.rs](https://docs.rs/image/0.25.10/image/enum.DynamicImage.html#method.thumbnail)）。
- `resize` 可選 `FilterType`：Nearest / Triangle / CatmullRom / Gaussian / Lanczos3（[docs.rs](https://docs.rs/image/0.25.10/image/imageops/enum.FilterType.html)）。同一頁的 benchmark：3.58 MiB 測試圖縮到 300×225，在 i7-4770 上 Nearest 31 ms、Triangle 414 ms、CatmullRom 817 ms、Lanczos3 1170 ms。**100MP 只會更慢**，所以縮圖路徑不能用 Lanczos3 當預設。
- `fast_image_resize` 用 SIMD（SSE4.1／AVX2／Neon／Wasm SIMD128），開 `rayon` feature 可平行；但它明說「Resizer from this crate does not convert image into linear colorspace during a resize process」，要正確處理 sRGB 得自己先轉線性（[docs.rs](https://docs.rs/fast_image_resize/6.2.0/fast_image_resize/)）。

**建議**：縮圖用「先 DCT scale 或 Box 降採樣，再一次 Triangle/Lanczos3 到目標尺寸」的兩階段；pyramid 的每一層用 Box（2×2 平均），成本最低、品質足夠。

### 4.2 跳過全圖解碼：JPEG DCT scaling 與 PNG streaming

- `jpeg-decoder::Decoder::scale(requested_width, requested_height)` 的文件說它「efficiently scales the image by the smallest supported scale factor… currently implemented scale factors are 1/8, 1/4, 1/2 and 1」（[docs.rs](https://docs.rs/jpeg-decoder/0.3.2/jpeg_decoder/struct.Decoder.html#method.scale)）。100MP JPEG 要出 256px 縮圖，用 1/8 就是 156 萬像素，不是 1 億像素。
- `image` 沒有把 `scale()` 暴露出來（`ImageReader` 只有 `limits` / `no_limits` / `into_decoder`，見 [docs.rs](https://docs.rs/image/0.25.10/image/struct.ImageReader.html)），所以縮圖與「fit view 的快速預覽」可以考慮直接走 `jpeg-decoder`。這不算破壞「核心格式純 Rust」——`jpeg-decoder` 是純 Rust。
- PNG 可以用 `png::Reader::next_row()` 逐列解（[docs.rs](https://docs.rs/png/0.18.1/png/struct.Reader.html#method.next_row)），邊解邊降採樣，就不需要一次配置整張 400 MB。這條路是「>200MP 的 PNG」不 OOM 的主要作法。
- WebP/GIF/TIFF 等沒有等價的 scaled decode；退回「全解 + 降採樣」，並用像素上限擋掉過大的檔案。

### 4.3 快取格式

| 格式 | 優點 | 缺點 | 出處 |
| --- | --- | --- | --- |
| WebP lossless（VP8L） | 純 Rust、有 alpha、比 PNG 小 | `image` encoder「Right now only lossless encoding is supported」，且「does not reach the full potential of lossless WebP」 | [WebPEncoder](https://docs.rs/image/0.25.10/image/codecs/webp/struct.WebPEncoder.html) |
| JPEG q85 | 檔最小、encode 快 | 無 alpha、有壓縮失真 | — |
| PNG | 無損、什麼都支援 | 檔最大、encode 慢 | — |
| AVIF（`ravif`） | 檔更小 | encode 慢（100ms 級/張）、增加相依 | [image features](https://github.com/image-rs/image/blob/v0.25.10/README.md) |

Google 的比較：WebP lossless「23% better than ZopfliPNG and 42% better than libpng」（[WebP lossless study](https://developers.google.com/speed/webp/docs/webp_lossless_alpha_study)）。

**建議**：v1 用 **WebP lossless**，256px 長邊，檔名 `{blake3}.webp`；若日後 cache 太大，再加「不透明照片用 JPEG q85」的選項。不要用 PNG（純浪費空間），也不要在 v1 引入 AVIF encoder（慢又增相依）。

### 4.4 cache key、位置、失效、清理

- **key**：`blake3(canonical_path_bytes || mtime_ns_le || size_le || "thumb-v1" || thumb_size_le)`。`blake3` 是快速 cryptographic hash（[docs.rs](https://docs.rs/blake3/1.8.9/blake3/)）。用 `std::fs::Metadata` 的 `modified()` + `len()`，Oculante 只用了 size 是反例。
- **位置**：`directories::ProjectDirs::from("", "", "image-viewer").cache_dir()/thumbnails/v1/<hash[0..2]>/<hash[2..4]>/<hash>.webp`。兩層 fanout 避免單一目錄上萬檔（`ProjectDirs` 文件見 [docs.rs](https://docs.rs/directories/6.0.0/directories/struct.ProjectDirs.html)）。地圖把「位置」列為未定，這裡提出的是建議值。
- **失效**：mtime/size 變了就換 key，舊檔自然孤兒化；掃描時**不要**先解碼再比對，先 `stat` 比 key 存在與否。
- **清理**：啟動後在背景做一次「總大小 > 512 MB 就依 mtime 刪最舊」，或每次啟動刪超過 30 天未用的。不要在前景做。
- **原子寫入**：寫 `*.tmp` 再 `rename`，避免半張縮圖被讀到。

### 4.5 目錄掃描與產生時機

- 只掃當前層（地圖規定），用 `std::fs::read_dir`；**不要**在掃描時解碼或探測 magic——用副檔名過濾，解不開就顯示 placeholder。1000 個檔案的 `stat` 是毫秒級，解碼是秒級。
- 縮圖**按需**產生：可見範圍 ±2 個畫面，2 條 thread，優先權低於主圖解碼。使用者快速捲動時，舊請求用 generation 丟棄。
- 自然排序在建立清單時一次做完（自寫 collator 或用現成 crate），不要每幀重排。
- 檔案監看（`notify` 9.0.0，見 [docs.rs](https://docs.rs/notify/9.0.0/notify/)）不在 v1；地圖把它列在 Not yet specified。

---

## 5. 背景解碼、取消與背壓

### 5.1 選項比較

| 方案 | 適不適合 CPU-bound 解碼 | 取消 | 背壓 | 備註 |
| --- | --- | --- | --- | --- |
| `rayon` 自訂 `ThreadPool` | 適合（work-stealing、CPU 密集） | **沒有 cancel API**，只能任務內輪詢 flag | 無（`spawn` 進佇列就跑） | `ThreadPoolBuilder::num_threads` / `build` / `build_global`（[docs.rs](https://docs.rs/rayon/1.12.0/rayon/struct.ThreadPoolBuilder.html)）；`ThreadPool` 只有 spawn/install/broadcast/scope（[docs.rs](https://docs.rs/rayon/1.12.0/rayon/struct.ThreadPool.html)） |
| `crossbeam-channel` + 自建 threads | 適合，控制最細 | 自己實作 | `bounded(cap)` 的 `send` 會阻塞（[docs.rs](https://docs.rs/crossbeam-channel/0.5.17/crossbeam_channel/fn.bounded.html)） | 最適合「一個 decode lane + 一個 thumbnail lane」 |
| `tokio` + `spawn_blocking` | 可以但不划算 | `abort` 無效：文件明說「tasks spawned using `spawn_blocking` cannot be aborted」（[docs.rs](https://docs.rs/tokio/1.54.1/tokio/task/fn.spawn_blocking.html)） | `mpsc::channel` 有背壓（[docs.rs](https://docs.rs/tokio/1.54.1/tokio/sync/mpsc/fn.channel.html)） | 阻塞池預設上限 512（[Builder](https://docs.rs/tokio/1.54.1/tokio/runtime/struct.Builder.html#method.max_blocking_threads)），對 400 MB 緩衝區太多 |
| `tokio-util` `CancellationToken` | 只對 async task 有效 | 原生 | — | `cancel()` / `cancelled()` / `child_token()`（[docs.rs](https://docs.rs/tokio-util/0.7.20/tokio_util/sync/struct.CancellationToken.html)） |

### 5.2 建議模型：兩個 lane、generation、有界事件

```
UI thread (egui update)
  │  1. 使用者換圖 / 平移 / 縮放
  │  2. generation.fetch_add(1)  → 舊工作全部作廢
  │  3. 送 Job { gen, kind: Probe|Decode|Tiles{level, rects}, priority } 到 bounded(2) 佇列
  │  4. 每幀從 event channel drain ≤ N 筆 / ≤ B bytes，上傳 tile
  ▼
decode lane（1 條專用 thread，內部用 rayon pool 做 tile/pyramid 平行）
  │  Probe  → 尺寸 / EXIF / ICC / 可否 scaled decode
  │  Decode → 解碼（或 scaled decode）→ orientation 座標 → sRGB → pyramid
  │  Tiles  → 從 pyramid 切 tile、編碼成上傳用 bytes
  ▼
event channel: bounded(32)  Event::{Meta, LevelReady, TileReady(Arc<[u8]>), ThumbReady, Error}
  ▲
thumbnail lane（2 條 thread，低優先權）→ 只送 ThumbReady
```

- **decode 一次只跑一個。** 換圖時若 decode 正在跑，標記 `gen` 作廢，讓它跑完並丟掉結果（**不要**平行開第二個 decode，否則記憶體瞬間 ×2），排隊的新圖等它結束。這是唯一能同時保證「不 OOM」與「不卡 UI」的簡單做法。
- **取消粒度**：`image` 的 decode 是 black box，打不斷；所以取消點放在 (a) decode 回來的瞬間、(b) pyramid 每個 level 之間、(c) 每個 tile 之前。pyramid 與 tile 是最花時間也最容易切的階段。
- **generation 用 `Arc<AtomicU64>`**，worker 在每個檢查點 `load(Relaxed)`；不要用 `Mutex<bool>`。
- **事件通道有界**：容量以「byte」估，不是筆數。32 筆 × 1 MB tile = 32 MB，可接受；若 tile 更大就要調小。
- **UI 每幀只 drain 有限量**：例如 64 筆或 16 MB，超過就留到下一幀（egui 的 `request_repaint` 會驅動下一幀）。從 worker 呼叫 `ctx.request_repaint()` 是官方支援的（文件說「If called from outside the UI thread, the UI thread will wake up and run… this will work on eframe」，見 [docs.rs](https://docs.rs/egui/0.38.0/egui/struct.Context.html#method.request_repaint)）。

### 5.3 背壓的實際形狀

- 佇列容量 2（當前 + 下一個）就夠；超出的請求直接覆蓋舊的（coalesce），不要讓使用者連按 10 次下一張就排 10 個 decode。
- 上傳端用「每幀 byte 預算」而不是「每幀張數」，因為 tile 大小固定時兩者等價，但換 tile size 時 byte 預算才不會爆。
- VRAM 端：`LruCache<TileKey, TextureHandle>` + `HashSet<TileKey>`（pinned）。evict 時先丟「不在可見範圍、且 level 較遠」的；`TextureHandle` drop 就會 free（§3.2(7)）。

### 5.4 為什麼不用 async

v1 沒有網路 I/O，所有工作都是 CPU + 本機檔案。async 的好處（大量並行 I/O、計時器）用不到，壞處（runtime、`Send` 約束、`spawn_blocking` 不可 abort、除錯困難）全都要付。唯一合理的使用點是「UI 需要定時 poll」——而 egui 本身每幀 poll 就解決了。

---

## 6. 預載策略

沒有找到夠強的一手來源講「預載界線」，以下是工程判斷，請在規格裡標成 heuristic：

- **只預載 ±1 張**（前進方向優先：正在往後翻就載下一張）。±2 只在「目前圖已完全可顯示、且記憶體水位 < 50% 預算」時才做。
- **只預載「fit level」**（約 viewport 解析度的縮圖，2–8 MP），不要預載全解析度。預載 100MP 全圖等於先吃掉 400 MB，換來的是「下一張的第一幀快 300 ms」——不值得。
- **觸發條件**：目前圖的 fit level 已上傳、且 (a) 使用者 idle > 300 ms 或 (b) 目前圖的所有可見 tile 已完成。不要在 decode 期間插隊。
- **取消**：換圖就 `generation++`，預載自然作廢。
- **跳過貴的格式**：RAW／PDF／影片不預載（它們的 backend 成本高且可能有副作用）。
- **目錄邊界**：到最後一張就不要預載，避免把「開檔」變慢。

---

## 7. EXIF 轉正與 ICC→sRGB 在管線中的位置

### 7.1 正確順序

```
probe（讀 header：尺寸、orientation、ICC 有無、可否 scaled decode）
  → decode（全圖或 scaled）
  → 【座標】套 EXIF orientation（顯示空間）
  → 【色彩】ICC → sRGB（v1 略過）
  → 【量化】轉 8-bit RGBA sRGB
  → pyramid（每層 1/2，Box filter）
  → tiles / thumbnails
  → cache（磁碟與 GPU 都快取「已轉正、已 sRGB」的結果）
```

**兩個「為什麼」**：

- **orientation 必須在任何座標系之前**：tile 的 `(x, y)` 是顯示空間的座標；若先切 tile 再轉正，tile 索引、pan 位移、crop 矩形全部要重算。把 orientation 折進「source rect → display rect」的映射，比起對 400 MB 的 buffer 做 transpose 便宜太多。
- **ICC 必須在 resize 之前**：在錯的色彩空間做降採樣，誤差會被後面的層層縮放放大；而且 cache 裡的東西必須是「可直接顯示」的 sRGB，否則每次顯示都要再轉一次。

### 7.2 EXIF orientation 的實作細節

- `image` 的 `ImageDecoder::orientation()` 回傳 `metadata::Orientation`，預設是 `NoTransforms`；`DynamicImage::apply_orientation()` 會依 orientation 旋轉/翻轉（[docs.rs](https://docs.rs/image/0.25.10/image/trait.ImageDecoder.html)、[DynamicImage](https://docs.rs/image/0.25.10/image/enum.DynamicImage.html#method.apply_orientation)）。
- `Orientation` 有 8 個變體：`NoTransforms`、`Rotate90`、`Rotate180`、`Rotate270`、`FlipHorizontal`、`FlipVertical`、`Rotate90FlipH`、`Rotate270FlipH`（[docs.rs](https://docs.rs/image/0.25.10/image/metadata/enum.Orientation.html)）。**注意 `apply_orientation` 的文件說「for some orientations cannot be efficiently applied in-place… will make a copy of the image internally」**——100MP 就是多 400 MB，所以不要用它，改用座標映射。
- 若 format backend 沒有透過 `image` 的 decoder 提供 orientation（例如某些 RAW/HEIC 路徑），可以用 `kamadak-exif` 直接讀 container 的 `Tag::Orientation`（值是 1..=8，官方範例就是這樣讀的：[docs.rs](https://docs.rs/kamadak-exif/0.6.2/exif/)）。
- **EXIF 的 thumbnail（IFD1）可能也有自己的 orientation**；縮圖路徑要一起處理，否則目錄裡可能出現躺著的縮圖。

### 7.3 ICC→sRGB 的位置與現實

- **GPU 不會幫你做**：WebGPU 規格說 texture 不是 color managed，`-srgb` 只套 gamma 曲線（[spec](https://www.w3.org/TR/webgpu/)）。所以就算把 JPEG 的 ICC profile 丟給 GPU，也只會得到「套了 sRGB 曲線」的錯誤顏色。
- **profile 從哪來**：`ImageDecoder::icc_profile()` 回傳內嵌 profile 或 `Ok(None)`（[docs.rs](https://docs.rs/image/0.25.10/image/trait.ImageDecoder.html)）。容器層的位置：PNG 是 `iCCP` chunk（[W3C PNG spec](https://www.w3.org/TR/png-3/#11iCCP)）、WebP 是 `ICCP` chunk（[WebP container spec](https://developers.google.com/speed/webp/docs/riff_container#iccp)）、JPEG 是 APP2 的 `ICC_PROFILE`（ICC 規格 Annex B，見 [ICC specs](https://www.color.org/icc_specs2.xalter)；`image` 的 decoder 已幫你抽好）。
- **轉換**：`lcms2::Transform::new(&src, PixelFormat::RGB_8, &srgb, PixelFormat::RGBA_8, Intent::Perceptual)` + `transform_pixels`（[docs.rs](https://docs.rs/lcms2/6.3.0/lcms2/struct.Transform.html)）；純 Rust 替代是 `moxcms` 0.9.2（[crates.io](https://crates.io/crates/moxcms)）。兩者都只在 CPU 上跑。
- **v1 的處置**：地圖已把色彩管理列為 out of scope。所以 v1 的行為是：**若有 ICC 且不是 sRGB，照常顯示（會有色偏）並記一筆 warning；程式碼留 `ColorTransform` 這個介面點，但實作是 identity**。不要偷偷跳過 profile 又不記錄，否則以後很難除錯。

### 7.4 影像格式的色深

`image` 的 `DynamicImage` 可能是 8-bit 或 16-bit（`Rgb16` 等）。v1 只做 sRGB，所以管線在「量化」階段統一降到 8-bit RGBA；16-bit 的處理（HDR/廣色域）留給 v2。降 bit 時用 round-to-nearest，不要 truncate（否則暗部會偏）。

---

## 8. 三個可選架構

### 8.1 架構 A：egui 原生分塊 + CPU pyramid（v1 建議）

**資料流**

```
[open file]
   │ probe (header only)
   ▼
[decode lane]  decode (scaled if possible)
   │  ├─ orientation（座標映射，不複製）
   │  ├─ ICC→sRGB（v1: no-op）
   │  └─ 8-bit RGBA
   ▼
[pyramid]  level 0 = 全圖；level k+1 = level k 的 1/2（Box, rayon）
   │        只保留「最近用到的 2–3 層」在 CPU（LRU）
   ▼
[tile 切分]  512×512，右/下緣不足補齊
   │
   ├── fit view：選 level 使 level 寬 ≥ viewport 寬，上傳「一張」texture
   └── 100% zoom：只切可見 rect 覆蓋的 tile，逐張上傳
   ▼
[egui]  TextureHandle（512×512 Rgba8Unorm），每個 tile 一個 Image widget
        不可見的 tile 立即 drop（TextureHandle::drop → free）
```

**參數**

| 項目 | 值 | 理由 |
| --- | --- | --- |
| tile size | 512×512 | 1 MB/tile；64 的倍數（256-byte row 對齊）；100MP → 20×20=400 tiles |
| texture 格式 | `Rgba8Unorm` | 與 egui 內部一致（§3.2(4)） |
| pyramid 層數 | 到 1×1 或 32px | 選 level 時需要細粒度 |
| CPU LRU | 以 bytes 計，預設 1.5 GB | 100MP 全圖 + 1/3 pyramid |
| VRAM 預算 | 256 MB（可設定） | 256 張 512² RGBA；實際只會用可見的 30–60 張 |
| 每幀上傳 | ≤ 16 MB | ~16 tiles；避免 frame spike |
| 執行緒 | decode 1 + rayon N−1 + thumbnails 2 | 不要讓縮圖搶主圖的核 |

**風險**

- **多 draw call**：40 張 tile 就是 40 個 draw call；對桌面 GPU 沒問題，但在內顯／Wayland 軟體路徑要實測。
- **CPU 記憶體**：100MP 全圖 400 MB + pyramid 133 MB；若同時預載就會翻倍。需要硬上限與「拒絕」路徑。
- **level 選擇錯誤會有 aliasing**：規則必須是「level 解析度 ≥ 畫面需要」，否則 egui 的 bilinear 會縮小時閃爍。
- **視窗 resize 要重選 level**：debounce 100 ms，避免每幀重傳 texture。
- **egui 的 texture 上限是 device 的 8192**：fit level 的寬度要 clamp 到 8192；4K 螢幕的 3840 寬沒問題，但 8K 螢幕 + 200% 縮放就可能超。

### 8.2 架構 B：自訂 wgpu renderer（`PaintCallback`）+ GPU mip／atlas

**資料流**

```
[decode lane] → pyramid（CPU，同 A）→ tile bytes
        │
        ▼
[上傳器] 自建 staging ring（MAP_WRITE|COPY_SRC）→ copy_buffer_to_texture
        │  → texture array（每 layer 一個 512² tile + 自己的 mip chain）
        │     或 atlas（例如 1–2 張 8192×8192 的 Rgba8UnormSrgb）
        ▼
[GPU mip] 每個 atlas page 用 N−1 個 render pass 生成 mip（照 wgpu example）
        ▼
[render] egui_wgpu::CallbackTrait::paint 內：
         自己的 pipeline + sampler（trilinear / anisotropic）
         一次 draw 可見 tile（instanced quad 或一個大 quad + shader 取樣 atlas）
```

**好處**：一次 draw call、trilinear/aniso 品質、mip 在 GPU 生成（不用 CPU 記 level）、可以做 pan/zoom 的 shader 取樣（例如放大時用 Lanczos）。

**代價與風險**

- **wgpu 版本被 eframe 綁住**：`egui-wgpu 0.38` 用 `wgpu ^30.0`，不能用 31 的 API。
- **`PaintCallback` 的整合面**：`CallbackTrait::prepare` 拿 `&Device`、`paint` 拿 `&mut RenderPass`，資源要放 `CallbackResources`（[docs.rs](https://docs.rs/egui-wgpu/0.38.0/egui_wgpu/trait.CallbackTrait.html)）；`RenderState` 提供 `device`/`queue`/`adapter`/`target_format`（[docs.rs](https://docs.rs/egui-wgpu/0.38.0/egui_wgpu/struct.RenderState.html)），從 `eframe::CreationContext::wgpu_render_state` 取得（[docs.rs](https://docs.rs/eframe/0.38.0/eframe/struct.CreationContext.html)）。
- **色彩空間要自己顧**：`target_format` 通常是 `*Srgb`，shader 要輸出線性；若 atlas 是 `Rgba8UnormSrgb`，取樣已解成線性，直接輸出即可；若 atlas 是 `Rgba8Unorm`（像 egui），要自己 `linear_from_gamma`。這是 B 最容易出錯的地方。
- **atlas 碎片化／eviction**：tile 要放進 atlas 的 slot，需要 free-list；tile size 固定（512）可以讓這件事變簡單，但 8192² 的 atlas 只放得下 16×16=256 張（256 MB VRAM）。**atlas 上直接生成 mip 會讓粗層把相鄰 tile 混在一起（bleeding）**，所以要把 tile 分開放並留 gutter，或改用 texture array（每 layer 自己的 mip chain），後者較單純。
- **開發成本**：pipeline、bind group layout、atlas 管理、mip pass、validation 錯誤處理，大約是 A 的 3–5 倍程式碼。
- **測試**：需要 golden image 比對；地圖的測試策略尚未定。

**適用時機**：A 在 100% 縮放 pan 時掉幀（>16 ms/frame），或需要 aniso/trilinear 的 fit view 品質。

### 8.3 架構 C：磁碟 pyramid（DeepZoom 式）+ 磁碟 tile 快取

**資料流**

```
[第一次開檔]
  decode → orientation → sRGB → pyramid
     ├─ 寫 tile：<cache>/pyramid/<key>/<level>/<x>_<y>.webp
     └─ 寫 manifest.json（尺寸、tile size、層數、來源 mtime/size、版本）
[之後開檔]
  read manifest → 只讀「當前 level 的可見 tile」→ 上傳
[縮圖]
  直接讀 manifest 標記的某個低解析度 level → 不用另外生成
```

**好處**：開啟時間與記憶體都與「原圖像素」脫鉤；同一張圖重開是 O(可見 tile)；縮圖與 pyramid 共用同一份資料；可以支援 >500MP（因為不需要整張在 RAM）。

**代價與風險**

- **首次開啟更慢**：要 decode + 寫 tile（100MP 在 512 tile 下約 540 張含各層；256 tile 下約 2100 張，寫檔成本可能比 decode 還高），除非背景非同步寫、先顯示再補。
- **磁碟用量與 GC**：100MP 的 WebP tile pyramid 約 50–150 MB；需要與縮圖共用預算與清理政策。
- **檔案數**：數千個小檔對某些檔案系統（網路磁碟、FAT）不友善；可改用單一 pack 檔 + offset index。
- **一致性**：manifest 與 tile 要原子寫入，否則中斷會留下半套 cache；需要「版本 + 來源 mtime」判斷重建。
- **複雜度**：快取失效、部分寫入、並行開啟同一張圖，都是新的 bug 來源。

**適用時機**：>500MP 的圖成為需求，或「重開大圖要 1 秒內」是驗收條件。

### 8.4 比較

| 面向 | A：egui 分塊 | B：自訂 wgpu | C：磁碟 pyramid |
| --- | --- | --- | --- |
| 程式碼量 | 低 | 高 | 中高 |
| 首次開啟 | decode + pyramid（CPU） | 同 A | decode + 寫 tile（最慢） |
| 重開同一張 | 重做（除非另加快取） | 重做 | 最快 |
| 100MP 記憶體 | 400 MB + 133 MB | 同 A + atlas | 只有可見 tile |
| fit view 品質 | 好（CPU 降採樣 + bilinear） | 最好（trilinear/aniso） | 好 |
| 100% pan 幀率 | 中（多 draw call） | 高 | 中 |
| 相依風險 | 低（純 egui API） | wgpu 版本被 eframe 綁 | 磁碟/GC 邏輯 |
| 可漸進實作 | 是 | 否 | 是（可加在 A 上） |

---

## 9. 建議

### 9.1 v1 採架構 A

理由：

1. **只用 egui 公開 API**，沒有 wgpu 版本綁定問題，也沒有 validation error 導致 crash 的風險。
2. **R2 的 level 選擇規則**讓「egui 沒有 mipmap」不再是問題；這是本文最重要的設計發現。
3. 100MP 的 fit view 只需要一張 ~viewport 大小的 texture（≤ 8192），100% 只需要 ~40 張 tile，記憶體與 VRAM 都在可控範圍。
4. 資料模型（`ImageId`、`PyramidLevel`、`TileKey`、`SourceRect`）可以直接被 B/C 重用，不會重寫。

### 9.2 具體參數（可直接貼進規格）

| 項目 | 值 |
| --- | --- |
| tile size | 512×512 RGBA8 |
| level 規則 | `level_scale = 1/2^k`，選最小的 k 使 `level_width ≥ ceil(viewport_width_dp × pixels_per_point)` 且 `level_width/2 < 該值`；即保證 magnify ∈ [1,2) |
| fit view | 用上述 level 的完整一張 texture；寬高 clamp 到 8192 |
| 100% zoom | level 0，只切可見 rect + 1 tile 邊界 |
| 上傳 | 每幀 ≤ 16 MB；`write_texture` 起步，若 profiling 顯示配置抖動再換 staging ring |
| CPU 預算 | decoded bytes ≤ 1.5 GB；超過顯示「圖太大」並拒絕 |
| VRAM 預算 | 256 MB，LRU，可見 tile pinned |
| 執行緒 | decode 1、rayon N−1（N = 實體核）、thumbnails 2 |
| 事件通道 | `bounded(32)`，每幀 drain ≤ 64 筆或 16 MB |
| 取消 | `AtomicU64` generation；檢查點：decode 後、每層 pyramid、每張 tile |
| 預載 | ±1，只載 fit level，idle > 300 ms 才啟動 |
| 縮圖 | 256px 長邊、WebP lossless、`blake3(path+mtime+size+version)` 為 key |
| 快取目錄 | `ProjectDirs::cache_dir()/thumbnails/v1/`，512 MB 上限，啟動後背景 GC |
| EXIF | orientation 折進 tile 座標映射，不呼叫 `apply_orientation` |
| ICC | v1 identity + warning；介面點保留 |

### 9.3 何時升級

- **A → B**：100% 縮放 pan 時 frame time > 16 ms，或 level 交界出現明顯接縫／閃爍（需要 trilinear）。
- **A → C**：常開的圖 > 500MP、或同一批大圖重開頻繁、或記憶體峰值無法壓在 1.5 GB 內。
- **B 與 C 不互斥**：C 是資料層，B 是渲染層，可以先 C 再 B。

---

## 10. 風險與未驗證

1. **本文沒有跑任何 benchmark。** 所有「ms 級」數字都是估計或引用別人的機器；100MP 的實際 decode/pyramid/上傳時間必須用 fixture 實測（地圖的測試策略尚未定）。
2. **`egui` 0.38 的內部行為可能改變。** `mipmap_mode` 目前只有 `egui_glow` 支援、`egui-wgpu` 固定 `mip_level_count: 1`，這是 0.38.0 的原始碼事實；升級 egui 時要重新確認。
3. **wgpu 版本分歧。** 最新 wgpu 是 31.0.1，但 eframe 0.38 綁 `wgpu ^30.0`；文件與範例要看 30.x，不要照抄 31。
4. **eframe 的 8192 上限是程式碼寫死的**，不是硬體上限；若日後要開到 16384 必須自訂 `device_descriptor`，而且 GL backend 會拿到 `downlevel_webgl2_defaults()` 的 base limits，行為可能不同。
5. **取消無法打斷單一 decode。** 換圖時最壞情況要等目前 decode 跑完（100MP 可能 1–3 秒）；這是 `image` API 的限制，不是設計缺陷。若不可接受，需要換成可中斷的 decoder（例如自己寫 row-by-row 的 PNG/JPEG 路徑）。
6. **ICC 在 v1 是錯的（已知且接受）。** 有 ICC 的圖會色偏；地圖已把色彩管理列為 out of scope，但 spec 應明寫「v1 顯示非 sRGB 圖片可能有色偏」。
7. **磁碟快取的位置與清理還沒進地圖的 Decisions。** 本文提出的是建議；若 spec 採用，應同步更新地圖的 Not yet specified。
8. **HiDPI／Wayland fractional scaling 未驗證。** level 選擇要用 `pixels_per_point` 換算成實體像素，否則 200% 縮放會選到太低解析度的 level。地圖已把 HiDPI 列為未定。
9. **tile 上傳的 256-byte 對齊**只在 `copy_buffer_to_texture` 路徑需要；若一路用 `write_texture` 則 wgpu 自己處理。這點在實作前要用 wgpu 30 的 validation 再確認一次。
10. **多螢幕／視窗搬移**會改變 viewport 與 scale，需要重選 level；本文沒有設計這塊的狀態機。

---

## 參考資料

**wgpu / WebGPU**

- wgpu 30.0.2 `Limits`：<https://docs.rs/wgpu/30.0.2/wgpu/struct.Limits.html>
- wgpu 30.0.2 `DeviceDescriptor`：<https://docs.rs/wgpu/30.0.2/wgpu/type.DeviceDescriptor.html>
- wgpu 30.0.2 `AdapterInfo`：<https://docs.rs/wgpu/30.0.2/wgpu/struct.AdapterInfo.html>
- wgpu 30.0.2 `Queue`（`write_texture` / `write_buffer`）：<https://docs.rs/wgpu/30.0.2/wgpu/struct.Queue.html>
- wgpu 30.0.2 `MemoryHints`：<https://docs.rs/wgpu/30.0.2/wgpu/enum.MemoryHints.html>
- wgpu 30.0.2 `StagingBelt`：<https://docs.rs/wgpu/30.0.2/wgpu/util/struct.StagingBelt.html>
- WebGPU spec（texture 限制、copy 對齊、sRGB 不 color managed）：<https://www.w3.org/TR/webgpu/>
- wgpu mipmap example（31.0.1 的範例；30.x 概念相同）：<https://github.com/gfx-rs/wgpu/tree/v31.0.1/examples/features/src/mipmap>
- wgpu 版本：<https://crates.io/crates/wgpu>

**egui / eframe**

- egui 0.38 `RawInput`：<https://docs.rs/egui/0.38.0/egui/struct.RawInput.html>
- egui 0.38 `Context::load_texture` / `request_repaint`：<https://docs.rs/egui/0.38.0/egui/struct.Context.html>
- epaint `TextureOptions`（`mipmap_mode` 只有 glow）：<https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/textures.rs>
- `TextureHandle` drop：<https://github.com/emilk/egui/blob/0.38.0/crates/epaint/src/texture_handle.rs>
- egui-wgpu renderer（`mip_level_count: 1`、per-primitive draw）：<https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/renderer.rs>
- egui-wgpu device limits（8192）：<https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/setup.rs>
- egui-wgpu `max_texture_side()`：<https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/winit.rs>
- eframe 傳遞 max texture side：<https://github.com/emilk/egui/blob/0.38.0/crates/eframe/src/native/wgpu_integration.rs>
- egui shader（gamma / bilinear）：<https://github.com/emilk/egui/blob/0.38.0/crates/egui-wgpu/src/egui.wgsl>
- egui-wgpu `CallbackTrait`：<https://docs.rs/egui-wgpu/0.38.0/egui_wgpu/trait.CallbackTrait.html>
- egui-wgpu `RenderState`：<https://docs.rs/egui-wgpu/0.38.0/egui_wgpu/struct.RenderState.html>
- eframe `CreationContext`：<https://docs.rs/eframe/0.38.0/eframe/struct.CreationContext.html>

**image / 解碼**

- `image` 0.25.10 首頁：<https://docs.rs/image/0.25.10/image/>
- `DynamicImage`（`thumbnail` / `apply_orientation`）：<https://docs.rs/image/0.25.10/image/enum.DynamicImage.html>
- `imageops::thumbnail` 原始碼：<https://github.com/image-rs/image/blob/v0.25.10/src/imageops/sample.rs>
- `FilterType`（含 benchmark）：<https://docs.rs/image/0.25.10/image/imageops/enum.FilterType.html>
- `Limits`：<https://docs.rs/image/0.25.10/image/struct.Limits.html>
- `ImageReader`：<https://docs.rs/image/0.25.10/image/struct.ImageReader.html>
- `ImageDecoder`（`orientation` / `icc_profile` / `set_limits`）：<https://docs.rs/image/0.25.10/image/trait.ImageDecoder.html>
- `metadata::Orientation`：<https://docs.rs/image/0.25.10/image/metadata/enum.Orientation.html>
- `WebPEncoder`（只有 lossless）：<https://docs.rs/image/0.25.10/image/codecs/webp/struct.WebPEncoder.html>
- `image` features / README：<https://github.com/image-rs/image/blob/v0.25.10/README.md>
- `fast_image_resize`：<https://docs.rs/fast_image_resize/6.2.0/fast_image_resize/>
- `jpeg-decoder::Decoder::scale`：<https://docs.rs/jpeg-decoder/0.3.2/jpeg_decoder/struct.Decoder.html#method.scale>
- `png::Reader::next_row`：<https://docs.rs/png/0.18.1/png/struct.Reader.html#method.next_row>
- `kamadak-exif`：<https://docs.rs/kamadak-exif/0.6.2/exif/>

**並行 / 快取**

- `rayon::ThreadPoolBuilder`：<https://docs.rs/rayon/1.12.0/rayon/struct.ThreadPoolBuilder.html>
- `rayon::ThreadPool`（無 cancel）：<https://docs.rs/rayon/1.12.0/rayon/struct.ThreadPool.html>
- `crossbeam_channel::bounded`：<https://docs.rs/crossbeam-channel/0.5.17/crossbeam_channel/fn.bounded.html>
- `tokio::sync::mpsc::channel`（背壓）：<https://docs.rs/tokio/1.54.1/tokio/sync/mpsc/fn.channel.html>
- `tokio::task::spawn_blocking`（不可 abort）：<https://docs.rs/tokio/1.54.1/tokio/task/fn.spawn_blocking.html>
- `tokio::runtime::Builder`（blocking pool 512）：<https://docs.rs/tokio/1.54.1/tokio/runtime/struct.Builder.html>
- `CancellationToken`：<https://docs.rs/tokio-util/0.7.20/tokio_util/sync/struct.CancellationToken.html>
- `lru` 0.19.2：<https://docs.rs/lru/0.19.2/lru/struct.LruCache.html>
- `blake3`：<https://docs.rs/blake3/1.8.9/blake3/>
- `directories::ProjectDirs`：<https://docs.rs/directories/6.0.0/directories/struct.ProjectDirs.html>

**格式 / 色彩 / 業界做法**

- WebP lossless 比較：<https://developers.google.com/speed/webp/docs/webp_lossless_alpha_study>
- WebP container（`ICCP`）：<https://developers.google.com/speed/webp/docs/riff_container#iccp>
- PNG `iCCP`：<https://www.w3.org/TR/png-3/#11iCCP>
- `lcms2::Transform`：<https://docs.rs/lcms2/6.3.0/lcms2/struct.Transform.html>
- `moxcms`：<https://crates.io/crates/moxcms>
- libvips `dzsave`（256 tile、pyramid）：<https://www.libvips.org/API/current/method.Image.dzsave.html>
- Oculante（Rust/egui 影像檢視器參考實作）：<https://github.com/woelper/oculante>
  - 快取：<https://github.com/woelper/oculante/blob/master/src/cache.rs>
  - 縮圖：<https://github.com/woelper/oculante/blob/master/src/thumbnails.rs>
  - 相依：<https://github.com/woelper/oculante/blob/master/Cargo.toml>
