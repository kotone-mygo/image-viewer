# AVIF 走純 Rust 的 avif-decode＋rav1d，不用系統 libavif

v1.1 的 AVIF 改用純 Rust 的 `avif-decode` 3.0.0（BSD-3）→ `rav1d` 1.1.0（BSD-2）＋ `avif-parse` 2.1（MPL-2.0），Tier T1、feature `avif` 預設開；不連結系統 libavif／libdav1d。v1 規格原本寫的是「`image`＋`avif-native`＋系統 libdav1d」：`avif-native` 其實是 `image` 0.25.10 的 feature，不是 crate，而且它拉的是 C 的 dav1d，預設 build 會因為找不到 `dav1d.pc` 而失敗，除非設 `SYSTEM_DEPS_DAV1D_BUILD_INTERNAL=always` 去 git clone＋meson 編 dav1d。純 Rust 路線在 24 MP 上實測 138–167 ms（C 路線 192–210 ms）、峰值 RSS 169 MiB（C 路線 244 MiB）、binary 只多 3.1 MiB；代價是 `rav1d` 的 asm 在 x86／x86_64 需要建置期的 `nasm ≥2.14`，以及 `rav1d` 1.1.0 已很久沒有 release。

## Considered Options

- **`image`＋`avif-native`（C dav1d）**：v1 規格原路線。需要系統 libdav1d 或 vendored build（`dav1d.pc`／meson／ninja／nasm），預設 build 直接失敗；慢約 30%、記憶體多約 30%。
- **`libavif-sys` 0.18**：不是「系統 libavif」，它用 cmake 從 source 編 libavif 1.4.2；驗收機沒有 cmake，建不起來。
- **`zenavif` 0.1.6／`rav1d-safe`**：純 Rust、支援動畫與 ICC，但授權是 `AGPL-3.0-only OR Imazen-Commercial`，直接排除。
- **`avif-decode`＋`rav1d`**（選定）：純 Rust、BSD、比 C 路線快、還能交叉編譯到 Windows；代價是建置期 nasm 與上游 release 節奏。

## Consequences

- 預設 `cargo build` 在 x86／x86_64 需要 `nasm ≥2.14`；沒有 nasm 時 build script 會失敗，`--no-default-features` 可以繞過（AVIF 變成 `Unavailable`）。`docs/agents/environment.md` 與 spec 的建置段落都要記這條。
- 不需要 runtime `libdav1d`／`libavif`；規格的系統依賴表刪掉 dav1d 那一列。
- 新增風險 R21：`rav1d` 的 asm 建置需求＋上游久未 release；`avif-decode =3.0.0`、`rav1d =1.1.0` 精確 pin。
- `irot`／`imir` 不套用（`avif-parse` 不解析），含 90° 旋轉的檔案會顯示為未旋轉、寬高不交換；ICC 不讀取（只假設 sRGB）；EXIF orientation 走既有的 `kamadak-exif`。這些寫進 spec 的已知限制，不假裝支援。
- 動畫 AVIF（`avis` brand）→ `Unsupported`；`avif-parse` 先拿尺寸做 375 MP guard，再交給 `avif-decode`。
- Windows 的 `x86_64-pc-windows-gnu` 交叉建置已驗證成功；但沒有在 Windows 上實跑，仍只算測試建置（ADR-0005）。
