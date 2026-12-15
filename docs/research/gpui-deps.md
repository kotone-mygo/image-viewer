# GPUI 的版本、依賴、建置與封裝影響

- **研究票**：[kotone-mygo/image-viewer#31](https://github.com/kotone-mygo/image-viewer/issues/31)（地圖 [#28](https://github.com/kotone-mygo/image-viewer/issues/28)）
- **日期**：2026-12-15
- **分支**：`research/gpui-deps`
- **範圍**：以 2026-12 的可用版本為準，盤點 GPUI 對本專案版本、建置、依賴、並存、封裝與 CI 的影響；不寫產品程式碼，不跑 GUI。
- **方法**：只採 primary sources——crates.io API、GitHub repo 的 tag／commit／原始碼、crates.io 下載的 crate 原始碼（manifest、`build.rs`、`#[link]` 屬性）、上游 docs 與 CI workflow，以及本機的 `cargo metadata`／`pkg-config`／`ldd` 實測。所有版本與日期都是 2026-12-15 查詢或執行的結果。
- **事實／推論**：未特別標記者是查到的原文、原始碼或本票實測；標「（推論）」者是從原始碼或日期關係推得，上游沒有明文確認。

---

## 0. 結論摘要

| 面向 | 結論 |
| --- | --- |
| 上游與版本 | 官方 `gpui`／`gpui_platform` 0.3.0（2026-12-09，Apache-2.0）；主要開發已移到獨立 repo `zed-industries/gpui`。Zed 自己 pin git rev，不用 crates.io。0.2.2（2025-10-22）之後隔了約 13.5 個月才有 0.3.0，沒有固定的 release 節奏。 |
| Rust 工具鏈 | 目前相容：專案 `rust-version = 1.100`、本機 1.100.1、上游 repo pin 1.100.0。但上游明說沒有 MSRV、跟最新 stable，未來升級 gpui 可能迫使本專案升 Rust。 |
| Linux 建置／執行期 | 上游文件列出 `libxkbcommon-dev`、`libxkbcommon-x11-dev`、`libxcb1-dev` 等系統開發套件。原始碼層面 `gpui` 會直接連結 libxkbcommon、libxkbcommon-x11、libxcb；`zed-font-kit` 還會編譯 fontconfig／freetype 的 sys crate。這與 README「不連結 C 函式庫」及 spec §2.3、§3.8 第 20 條的「build 只靠純 Rust」衝突。 |
| Windows 測試建置 | 現行 `cargo xtask windows` 的 release 交叉編譯會在 `gpui_renderer_d3d11` 0.3.0 的 `build.rs` panic（本票重現）；需要 Windows 的 `fxc.exe` 或 pin 含 precompiled shader 支援的 main commit。上游文件只涵蓋原生 MSVC，未涵蓋 repo 現在用的 GNU target。 |
| egui／eframe 並存 | released 0.3.0 的 `gpui_platform` 與 egui 0.38 無法同時產生鎖檔：wasm 用 target-specific dependency 的 `unicode-properties = "=0.1.3"` 與 epaint 0.38 的 `^0.1.5` 衝突。上游 main 已在 2026-12-14 放寬；繞開 `gpui_platform`、直接依賴平台 crate 也能解析。但並存會多帶一套 wgpu 30／31、naga、accesskit 等重複套件，編譯與體積成本高。 |
| 封裝／CI | desktop entry、MIME、icon、install／uninstall 不變；若要維持 `StartupWMClass=image-viewer`，程式要設 GPUI 的 `app_id`。docs CI 只跑 `scripts/check-docs.py`，不需要動；目前沒有 build CI，但本機 gate 需要新的系統套件與可寫的 `CARGO_HOME`。 |
| 鎖檔與唯讀 cargo HOME | 現行 `Cargo.lock` 470 個套件；本票 scratch 的「egui＋gpui」解析為 726 個。新增 crate 與 git source 都要求可寫的 `CARGO_HOME`；`scripts/check.sh` 已會把唯讀的 `CARGO_HOME`／`CARGO_TARGET_DIR` 導到 `.worktrees/_scratch`。 |

**建議（供 map 決策，不是本票替 map 決定）**：

- 若遷移期間要跟 egui 0.38 並存、且要保留 release 版 Windows 交叉測試建置，單用 crates.io 0.3.0 不夠。以 2026-12-15 的狀態，可行候選是官方 main 的 git rev `1d0324f0ad2f57579df13f097c7cf337ffb16bc5`（含 #567、#558）搭配相符的 precompiled D3D11 shader；等包含這兩個修正的 crates.io 版本出現後，再改用 exact version pin。
- 若能接受不用 `gpui_platform` 而直接依賴 `gpui_platform_linux`／`gpui_platform_windows`，並在 Windows 端產生或準備 0.3.0 的 shader，則 exact pin 0.3.0 也可行，只是工作較多且偏離上游支援路徑。
- 不論選哪個版本，C 連結（libxkbcommon、libxcb）與 Windows shader 建置都需要 map 明確決策，並更新 spec／README；這不是 UI 程式碼可以自己吸收的成本。

---

## 1. 上游、版本、fork 與 license

### 1.1 來源與版本（2026-12-15）

Zed 在 2026-12-09 11:47Z 的 commit [`2b464f8c`](https://github.com/zed-industries/zed/commit/2b464f8cac9596dbcd4179fdca4b08b61b1c5040)（「gpui: Use GPUI from the zed-industries/gpui repository」）把 `crates/gpui` 從 monorepo 移除，改依賴獨立 repo 的 git rev；zed 的 `Cargo.toml` 現在是 `gpui = { git = "https://github.com/zed-industries/gpui", rev = "8b275c12f6cf8a08607308fdada607dc163741e9", default-features = false }`（[zed Cargo.toml:507](https://github.com/zed-industries/zed/blob/main/Cargo.toml#L507)）。同一天 17:39Z 才在 crates.io 發布 `gpui` 0.3.0。

| 項目 | 版本 | 日期 | 備註 |
| --- | --- | --- | --- |
| 官方 `gpui` | **0.3.0** | 2026-12-09 | crates.io；Apache-2.0；repository 指向 `zed-industries/gpui` |
| 官方 `gpui_platform` | **0.3.0** | 2026-12-09 | 選 host backend 的 facade；Linux 要開 `wayland`／`x11` features，Windows 用預設 features |
| 官方 platform／renderer／helper crates | **0.3.0** | 2026-12-09 | `gpui_platform_linux`、`gpui_platform_windows`、`gpui_platform_macos`、`gpui_renderer_wgpu`、`gpui_renderer_d3d11`、`gpui_macros`、`gpui_shared_string`、`gpui_util`、`gpui_scheduler` 等；彼此 pin `=0.3.0` |
| 官方 0.2 系列 | 0.2.0／0.2.1／0.2.2 | 2025-10-09／10-14／10-22 | repository 欄位是 `zed-industries/zed`；沒有獨立 `gpui_platform`，也沒有 0.2.3 |
| 官方 snapshot（`gpui-pre`） | 0.3.0–0.3.16 | 2026-09-03–12-07 | 從 Zed monorepo 匯出的週更 snapshot；套件名稱是 `gpui-pre`／`gpui-pre-*`，不是正式 release |
| 社群 fork（`gpui-ce`） | 0.3.0 | 2026-10-20 | repository `gpui-ce/gpui-ce`；main 已是 0.4.0（未發布）；另一個 release 0.2.2 是 2026-08-28 |

- `gpui` 0.3.0 的 tag `v0.3.0` 是 release commit [`531fd5d`](https://github.com/zed-industries/gpui/commit/531fd5df2f7fb9c6f8406f885c5254dfa5755ba9)（2026-12-09 17:31Z），它的 parent 是 `569d7cb873edffc25e47794f0c240c07bc01703f`（source revision）。[RELEASING.md](https://github.com/zed-industries/gpui/blob/main/RELEASING.md) 說明 release commit 的 parent 才是實際 GPUI revision；crates.io 發布由 Zed 的 `publish_gpui` workflow 從專用的 release branch 產生。
- 獨立 repo 的 main 持續前進：`569d7cb` 到 [`1d0324f0`](https://github.com/zed-industries/gpui/commit/1d0324f0ad2f57579df13f097c7cf337ffb16bc5)（2026-12-14 18:04Z）之間有 158 個 commits；Zed 的 pin `8b275c12` 是 2026-12-13 的 rev，且 **早於** 下面兩個修正（#567、#558）。也就是說，發布的 0.3.0 和 Zed 實際使用的 rev 都不是 2026-12-14 的最新 main。
- 官方目前沒有 v0.3.0 的 GitHub Release 物件；GitHub 上只有 tag `v0.3.0` 與 shader 專用 release。crates.io 與 tag 是版本的來源。

### 1.2 發佈節奏與 pre-1.0 breaking 政策

- `gpui` README（[v0.3.0](https://github.com/zed-industries/gpui/blob/v0.3.0/README.md)）明寫 **pre-1.0**，releases 可以含 breaking API changes；又寫 **不保證 MSRV**、追最新 stable（`rustup update stable`）。`Cargo.toml` 沒有 `rust-version` 欄位。
- crates.io 的官方 release 歷史很稀疏：0.2.0–0.2.2 是 2025-10 的 13 天內，接著到 2026-12-09 才出 0.3.0（約 13.5 個月）。[RELEASING.md](https://github.com/zed-industries/gpui/blob/main/RELEASING.md) 描述的是人工協調的版本與日期，沒有固定 cadence，也沒有 LTS／backport 承諾。
- 0.3.0 相對 0.2.2 是大改：0.2.2 的 manifest 直接把 `wayland`／`x11` 放在 `gpui` features；0.3.0 的 crates.io layout 拆出 `gpui_platform`、平台 backend 與 renderer crates。之後 main 仍在改，`release_notes/breaking/` 在 1d0324f0 有 16 個 breaking-change 片段。
- 上游最重視的 consumer（Zed）用 git rev，而不是 crates.io 版本。對本專案的意義是：**把 0.3.0 當成一個事件，不是一條有修補版本的穩定線**；要 pin，且升級要當獨立任務。

### 1.3 snapshot 與社群 fork

- **`gpui-pre`**：最後版本 0.3.16（2026-12-07）是 `zed@344bcda06a42124147911e689684d48a8853ef6b` 的 snapshot，套件 metadata 記為 `zed-version = "0.2.2"`。Zed 在 12-09 移除 monorepo 的 `crates/gpui` 後，crates.io 到 12-15 都沒有新的 `gpui-pre`（推論：這條 snapshot 管道已停止）。它使用不同的 crate 名稱，也不提供 semver 承諾，不建議當產品候選。
- **`gpui-ce`**：GitHub 上約 1.8k stars、2026-12-14 仍有 push；最新 crates.io 版本是 0.3.0（2026-10-20），main 版本已是 0.4.0，crate 的 `lib` 名稱仍是 `gpui`（套件名稱 `gpui-ce`）。它有自己持續的 changelog，聲明「somewhat adheres to SemVer, aside from the major version being 0」；README 自述「mostly API compatible with upstream, but that is changing」。0.3.0 已把 `AppContext` 改為 subdomain traits、`DefiniteLength::Fraction` 改 `Relative`、顏色型別改動；未發布的 main 又在換用 Parley 0.12／Fontique 0.12 與移除舊的 `ParleyTextSystem` 建構子。它有自己的平台 crate 與 `rust-version = 1.95`（[0.3.0 changelog](https://github.com/gpui-ce/gpui-ce/blob/main/CHANGELOG.md)、[main 的 gpui crate manifest](https://github.com/gpui-ce/gpui-ce/blob/main/crates/gpui/Cargo.toml)）。
  - 這是活躍的獨立 fork，不是 drop-in replacement：要嘛從官方 API 重新對齊，要嘛付出 fork 的 API 研究成本。除非官方 version 在文字、Wayland 或某個必要平台行為上被證實卡死，否則先不列為候選。
- crates.io 上還有 `gpui-unofficial`、`parallax-gpui`、`mhr-gpui` 等別的 fork／snapshot 套件；本票只深入查 `gpui-ce`，其餘沒有逐一評估。

### 1.4 License

- crates.io 的 `gpui` 0.3.0、`gpui_platform` 0.3.0 與所有 platform／renderer crates 都是 **Apache-2.0**；repo 根目錄有 `LICENSE-APACHE`，README 也明寫 Apache-2.0。Zed 應用本體是 GPL-3.0-or-later（Zed README 的說明是「primarily under GPL-3.0-or-later, with Apache-2.0 components where marked」），但 gpui crates 的 manifest 各自標示 Apache-2.0；使用發布的 gpui crates 不會因 Zed 本體而變成 GPL。
- `gpui-ce` 的 repo 與 crates.io 版本也是 Apache-2.0。`gpui-pre` 0.3.16 也是 Apache-2.0。`zed-font-kit` 0.3.0 是 MIT OR Apache-2.0（[crates.io](https://crates.io/crates/zed-font-kit)）。
- 本票對 gpui-only Linux graph 做 metadata license 快照（496 個可達套件，未逐一讀 LICENSE 檔）：絕大多數是 MIT／Apache 系列；有 `option-ext` 的 MPL-2.0、`self_cell` 的 Apache-2.0 OR GPL-2.0-only（可選 Apache），沒有 GPL-only／AGPL 套件。這不是法律審查，也不是對所有目標平台的窮盡掃描。
- 舊的 `gpui` 0.1.0（2022-06-23）是 MIT、已 yanked；與現在的 0.2／0.3 系列無關。

---

## 2. Rust 工具鏈

| 項目 | 值 | 來源 |
| --- | --- | --- |
| 本專案 `rust-version` | 1.100 | [`Cargo.toml:5`](../../Cargo.toml#L5)、spec §2.1 |
| 本機 `rustc`／`cargo` | 1.100.1 | `scripts/env-probe.sh`（2026-12-15） |
| 上游 repo `rust-toolchain.toml` | channel 1.100.0（v0.3.0 與 main 相同） | [`rust-toolchain.toml`](https://github.com/zed-industries/gpui/blob/v0.3.0/rust-toolchain.toml) |
| 上游 Zed 應用 repo | 1.100.0 | [zed rust-toolchain.toml](https://github.com/zed-industries/zed/blob/main/rust-toolchain.toml) |
| gpui edition | 2024 | gpui manifest |
| 上游 MSRV 承諾 | 無；README 要最新 stable | gpui README |
| gpui-only Linux graph 內最高 `rust_version` | 1.96（`parlance` 0.1.2） | 本票 `cargo metadata` |
| 本專案 Linux graph 內最高 `rust_version` | 1.98（`avif-decode` 3.0.0；本專案自己是 1.100） | 本票 `cargo metadata` |

- **現在相容**：1.100.1 高於上游 repo 實際 pin 的 1.100.0，也高於依賴宣告的 MSRV。gpui 0.3.0 使用 edition 2024；在 0.3.0 的 `src` 中沒有找到 `#![feature`（grep）。
- **不是保證**：上游 README 明說沒有 MSRV、跟最新 stable；repo pin 的 1.100.0 是開發工具鏈，不是 MSRV 宣告。未來 `cargo update` 拉進較新的 gpui commit 或 release，可能要求比 1.100 更新的 stable。那時本專案的 `rust-version`、spec §2.1 與開發機都要一起升。反過來說，目前沒有理由為了 gpui 改 1.100。
- `gpui-ce` 0.3.0 自己宣告 `rust-version = "1.95"`，也相容；但 fork 的 MSRV 與官方不同，選 fork 會多一條追蹤項。
- 上游 repo 的 `rust-toolchain.toml` 只在開發 gpui 自己時生效；當它被當成 git／crates.io 依賴時，使用本專案的工具鏈。因此「上游 pin 1.100.0」只能當成它目前會在 1.100 上建置的證據。

---

## 3. Linux 建置與執行期依賴

### 3.1 上游列出的系統套件

上游 [v0.3.0 的 Linux 文件](https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/platforms/linux.md) 對 Debian／Ubuntu 的指令是：

```sh
sudo apt install build-essential pkg-config libfontconfig-dev \
  libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1
```

文件同時要求一個能提供相容 Vulkan 或 OpenGL adapter 的驅動；功能上是 Wayland 或 X11，兩者 feature 都要開才會兩個都支援。上游 CI 的 [`linux-deps` action](https://github.com/zed-industries/gpui/blob/v0.3.0/.github/actions/linux-deps/action.yml) 另外列了 `libx11-xcb-dev`、`libxcb-randr0-dev`、`libxcb-xfixes0-dev`，但沒有列 `libxcb1-dev`、`libvulkan1`；兩份清單不完全相同，文件那份是給使用者的最小集合。

### 3.2 哪些 crate 真的把 C 函式庫帶進來

| crate／feature | 系統依賴 | 機制 |
| --- | --- | --- |
| `xkbcommon` 0.8.0（`gpui_platform_linux` 的 `wayland`／`x11` feature 都會開） | libxkbcommon.so.0；X11 再加 libxkbcommon-x11.so.0 | crate 原始碼有 `#[link(name = "xkbcommon")]` 與 X11 模組的 `#[link(name = "xkbcommon-x11")]`，而且是直接呼叫，沒有 dlopen feature（[source](https://docs.rs/crate/xkbcommon/0.8.0/source/src/xkb/ffi.rs)） |
| `x11rb`（gpui 開 `allow-unsafe-code`，但**沒有**開 `dl-libxcb`） | libxcb.so.1 | `xcb_ffi` 的 raw FFI 有 `#[link(name = "xcb")]`；現行 eframe 0.38（winit 0.30.13）的圖則有 `dl-libxcb`，所以會 dlopen 而不是連結（[source](https://docs.rs/crate/x11rb/0.13.1/source/src/xcb_ffi/raw_ffi/ffi.rs)） |
| `wayland-backend`（gpui 開 `client_system` + `dlopen`） | 執行期 libwayland-client.so.0 | `wayland-sys` 的 `build.rs` 在 `dlopen` 下直接 return，不連結；執行期動態載入（[source](https://docs.rs/crate/wayland-sys/0.31.11/source/build.rs)）。現行專案也已用 `dlopen`，所以這不是新增的執行期需求 |
| `zed-font-kit` 0.3.0（`gpui_renderer_wgpu` 的 `font-kit` feature） | **建置期** fontconfig／freetype 的 sys crate | gpui 用 `default-features = false` 依賴它，`source`／`loader-*` feature 都沒開；但它的 Linux target dependencies 無條件包含 `freetype-sys` 與 `yeslogic-fontconfig-sys`，兩個 sys crate 會編譯，`build.rs` 跑 pkg-config（fontconfig-sys 只有開 `dlopen` 才跳過）。因此建置需要 `libfontconfig-dev`（與 freetype dev，通常由 fontconfig dev 帶入）。這兩個 crate 的程式碼沒被 feature 選中；**推論**是它們不會出現在最終 binary 的 DT_NEEDED，但本票未完成連結驗證 |
| `wgpu` 31（Linux） | Vulkan loader／driver（或 EGL） | 和現行 eframe 的 wgpu 30 同一類，執行期動態載入；上游文件列 libvulkan1。WSLg 的 lavapipe 是既有環境事實 |

### 3.3 對 README／spec 的意義

- 本專案 [`README.md:12`](../../README.md#L12) 寫「預設 build 仍不連結任何執行期 C 函式庫」；[`docs/spec/v1.md`](../spec/v1.md#L110) §2.3 寫 v1 的 `cargo build` 只靠 Cargo 與純 Rust 依賴，執行期只需要 Wayland／X11、portal、fontconfig；§3.8 不變量第 20 條（[`docs/spec/v1.md:519`](../spec/v1.md#L519)）甚至寫成「不鏈 C／系統函式庫……`cargo build` 只靠 Cargo」。v1.1 的 decoder 政策（§4.6）也把「需要 C／系統庫」當成 opt-in feature 的條件。
- 採用 gpui 後這三處都不再成立：**建置期**需要多個 `-dev`／pkg-config 系統套件，**連結期**會有 libxkbcommon、libxkbcommon-x11、libxcb，執行期還要這些 `.so` 與 Vulkan loader／driver。這不是 Decoder 的問題，而是 UI 層本身；所以不能靠 `--no-default-features` 或「Decoder 保持純 Rust」維持承諾。
- 如果「不連結 C」是硬需求，則 0.3.0 沒有可用的 feature 組合可以滿足；需要上游改成 dlopen（例如 xkbcommon／x11rb／font-kit 的替代路徑）或本專案 fork／patch。這是 map 需要明確拍板並寫進 v1.2 delta spec／README 的契約變更，不在原本 map 的已定範圍內。
- 目前（eframe 0.38）的對照：`Cargo.lock` 已經有 `yeslogic-fontconfig-sys 6.0.2`，但 `fontique` 以 `fontconfig-dlopen` 使用、`yeslogic-fontconfig-sys` 的 `dlopen` feature 有開；shared target 中既有 release binary 的 `ldd` 只有 `libgcc_s.so.1`、`libm.so.6`、`libc.so.6`、`ld-linux`（檔案大小 50 MB，mtime 2026-12-11）。所以目前是真的沒有 C UI 連結；gpui 會改變這點。
- spec §2.3 的執行期清單也要擴充為實際的 X11／Wayland 所需的程式庫（至少 libxkbcommon、X11 的 libxkbcommon-x11／libxcb）與 Vulkan loader／driver；`fontconfig` 本來就在清單裡。

### 3.4 本機狀態與本票嘗試

- 本機 pkg-config 對上游文件那份清單的模組都有：fontconfig 2.17.1、freetype2 26.5.20、wayland-client 1.24.0、xkbcommon 1.13.1、xkbcommon-x11 1.13.1、xcb 1.17.0、vulkan 1.4.341、egl 1.5；`libvulkan.so.1`、`libxkbcommon-x11.so.0`、`libxcb.so.1` 也在 `/usr/lib/x86_64-linux-gnu/`。CI 清單獨有的 `x11-xcb`、`xcb-randr`、`xcb-xfixes` pkg-config 模組本機沒有，但它們不在文件清單上；本票沒有驗證它們是不是必要。
- 本票在 scratch 建了一個只含 `gpui` + `gpui_platform`（Linux features）的最小 crate，以 `CARGO_HOME`／`CARGO_TARGET_DIR` 指到 scratch，執行 `cargo build -j 8`：編到第 269 個 crate 時被 OOM killer 終止，沒有完成連結，也沒有產生 binary。log 確實看到 `freetype-sys 0.20.1` 與 `yeslogic-fontconfig-sys 6.0.2` 被編譯；這證明建置期需要這兩個 sys crate，但不能拿來當「最終 binary 會連結 fontconfig／freetype」的證據。這台 WSL 只有 7.6 GiB，記憶體壓力是後續 prototype 要留意的成本；不能據此判定 gpui 不可建置。
- 沒有跑出 gpui 的 `ldd`；3.2 的連結結論是從 crate 的 `#[link]` 與啟用的 feature 推出，還不是最終 link 的觀測。

---

## 4. Windows 測試建置

- 現行流程是 `cargo xtask windows`（[`xtask/src/main.rs:545`](../../xtask/src/main.rs#L545)）：建 `--release`、`--target x86_64-pc-windows-gnu`（[`xtask/src/main.rs:573`](../../xtask/src/main.rs#L573)），再 strip 並複製到 Windows。這是 ADR-0005 的 GNU 交叉建置，不是 Windows 原生 Rust。
- gpui 的 Windows backend 是 `gpui_platform_windows`；它的 default features 是 `["gpui/default", "d3d11"]`，即使用 `gpui_renderer_d3d11`（[Cargo.toml](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_windows/Cargo.toml)）。上游 Windows 文件要求 MSVC C++ build tools 與 Windows SDK，並明寫「These steps don't cover the GNU toolchain」（[Windows 文件](https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/platforms/windows.md)）；也就是說 GNU target 不是上游支援的路徑。
- **0.3.0 的 release 交叉建置會失敗**：`gpui_renderer_d3d11` 0.3.0 的 [`build.rs`](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_d3d11/build.rs) 在 target 是 Windows、host 不是 Windows、且沒有 `GPUI_SHADERS_DIR` 時，debug build 會寫入空的 placeholder shader，release build 直接 panic。本票以 `rustc --edition 2024 build.rs` 編譯它，再以 `CARGO_CFG_TARGET_OS=windows`、不設 `CARGO_CFG_DEBUG_ASSERTIONS`、不設 `GPUI_SHADERS_DIR` 執行，重現了這個訊息：

  > Release builds for Windows compile shaders with fxc.exe, which only runs on Windows. Set GPUI_SHADERS_DIR to a directory containing the .cso files from gpui_renderer_d3d11's OUT_DIR in a Windows build.

  `cargo xtask windows` 用的是 `--release`，所以現行指令會在 build script 就失敗。debug cross-build 的 placeholder 也不能拿來 smoke（無法建立 renderer）。
- 0.3.0 本身沒有 digest 驗證（只有 main 後來的 #558 才加）；`shaders.hlsl` 在 0.3.0 與 main 不同：0.3.0 的 sha256 是 `2ad091dc17a94084f160656f1bedd7fb76dbe0691e6a2908bd952cd94695b8e2`，main（1d0324f0）是 `db270063d381044aada257a34a68ca1ddc1b20025257a6050a45d4ff5cd279c0`。GitHub 上的 [shader release `shaders-d3d11-db270063d381`](https://github.com/zed-industries/gpui/releases/tag/shaders-d3d11-db270063d381) 是從 main 編的，裡面有 16 個 `.cso` 與 `shaders.sha256`；**不能**直接拿來當 0.3.0 的 shader。
- 可行的選項：
  1. Pin gpui 到 `1d0324f0`（含 #558 的 digest 驗證與 #567 的 unicode 放寬），使用該 commit 對應的 shader release，設 `GPUI_SHADERS_DIR`；可在 xtask 設定環境變數、把 17 KB 的 archive 與 checksum vendor 進 repo。build script 會檢查 digest，能避免 shader 與 HLSL 對不上。這也意味著要維護一個 git source 與外部 artifact。
  2. 針對 0.3.0 的 HLSL，在 Windows 端用 `fxc.exe`（Windows SDK）產生 16 個 `.cso`，再設 `GPUI_SHADERS_DIR`。這不需 Windows Rust，但要手動流程／腳本；0.3.0 沒有 digest 檢查。
  3. 在 Windows 原生用 MSVC Rust 建置整個 app；這會違反 ADR-0005 對「先裝 Windows rustup」的取捨（[ADR-0005](https://github.com/kotone-mygo/image-viewer/blob/main/docs/adr/0005-windows-test-build.md)），也會碰到 ext4 經 9p 的建置成本。
- Windows 的圖形與文字是系統 Direct3D 11／DirectWrite，`windows` crate 提供綁定；沒有看到 gpui 原始碼有 `target_env = "msvc"` 的硬 gate，且 WSL 已有 `x86_64-w64-mingw32-windres` 可處理 `gpui` 的 `windows-manifest`。理論上提供 shader 後 GNU cross 可能可以建，但上游沒有測這條路，本票也沒有執行 `cargo xtask windows`；這是 prototype 要驗證的項目，不是已確認可用的承諾。
- 本票沒有發現 Windows 端需要新的第三方 C runtime；新增的是 build-time 的 shader 工具（fxc 或相符的 precompiled `.cso`）。Windows 只做測試建置、不出安裝檔，所以 desktop entry／MIME／install 都不受影響。

---

## 5. egui／eframe 與 gpui 並存

### 5.1 released 0.3.0 的解析衝突

- 本票在 scratch 重現：`eframe` 0.38 + `egui` 0.38 + `gpui` `=0.3.0` + `gpui_platform` `=0.3.0` 的 `cargo metadata` 失敗。原因不是 wgpu，而是 `gpui_platform` 的 wasm target dependency `gpui_platform_web` 0.3.0 把 `unicode-properties` pin 成 `=0.1.3`；Cargo 會把所有 target 的依賴解析進同一份鎖檔，而 `epaint` 0.38 需要 `unicode-properties ^0.1.5`。上游 issue [#565](https://github.com/zed-industries/gpui/issues/565) 的說明適用同樣情況；修正 commit 是 [`caca3015`](https://github.com/zed-industries/gpui/commit/caca30157250c60601844cf71fe7319fc75059d8)（2026-12-14，`gpui_platform_web` 的 pin 改成 `0.1.3`），不在 0.3.0 裡。
- 這個衝突與 feature 無關：本票把 `gpui_platform` 設成 optional、default feature 只開 egui，Cargo 仍然失敗（optional dependency 仍在解析內）。所以「先把 gpui 放成 feature-gated optional，等要用再開」不能避開它。
- 可行繞法，依本票驗證：
  1. **不依賴 `gpui_platform`**，改在 `[target.'cfg(target_os = "linux")'.dependencies]` 放 `gpui_platform_linux`、Windows 放 `gpui_platform_windows`。這個組合的 `cargo metadata` 成功（released 0.3.0）。代價是入口不再用 `gpui_platform::application()`，要自己依 target 組 `gpui::Application::with_platform(...)`（例如 Linux 用 `gpui_platform_linux::current_platform(false)`）；上游文件推薦的 facade API 就沒了。
  2. Pin 官方 main（含 `caca3015`）或用 `[patch.crates-io]` 把 `gpui_platform_web` 換成放寬 pin 的本地副本；這能保留 `gpui_platform` 但不使用 released 0.3.0。
  3. 等包含該修正的下一個 crates.io release。
- 只依賴 `gpui`（不要 platform crate）不會觸發這個 pin，但 Linux 還是需要 `gpui_platform_linux`、Windows 需要 `gpui_platform_windows` 才能開視窗，所以實務上就是繞法 1。

### 5.2 並存的實際成本（本票 `cargo metadata` 量測）

| 解析圖 | `Cargo.lock` 內套件數 | Linux 可達套件數 |
| --- | --- | --- |
| 本專案現況（含 v1.1 格式） | 470 | 348 |
| scratch：只有 eframe／egui 0.38 + image + resvg | 362 | 235 |
| scratch：只有 gpui 0.3.0 + platform（Linux） + image + resvg | 648 | 496 |
| scratch：兩套並存，直接依賴 platform crates（避開 `gpui_platform` pin） | 726 | 563 |

- 相對於只含 egui 的 235 個 Linux 可達套件，加上 gpui 變成 563；`Cargo.lock` 也從 362 增加到 726。這些 scratch 不含本專案所有格式依賴，所以不是最終數字；現行 470／348 是本專案實際的數字。
- 重複套件有 41 個名稱、50 個多餘版本；關鍵的有 `wgpu` 30.0.2 + 31.0.1、`wgpu-core`／`wgpu-hal`／`wgpu-types`／`naga` 也各兩版、`accesskit` 0.24 + 0.25、`glow` 0.17 + 0.18、`fontdb` 0.23 + 0.24、`resvg`／`usvg` 0.49 + 0.51、`zbus` 5 + 6、`ashpd` 0.13 + 0.14、`calloop` 0.13 + 0.14。
- 本專案的 renderer 目前走 eframe 的 `wgpu` 30；gpui 0.3.0 的 Linux renderer 是 `wgpu` 31。兩個 major 可以在同一個 cargo graph 共存，但不能共用同一個 `wgpu::Device`／texture／pipeline。也就是說，遷移期間兩套 UI 各自有完整的圖形 stack，無法把舊 renderer 的 GPU 資源直接交給 gpui（反之亦然）；「只換 UI 層」在依賴層面仍然是兩套 renderer。
- 另一種降低並存成本的方向（切到 egui glow，只留 gpui 的 wgpu 31）要改目前 renderer 的 wgpu 路徑，屬於 rendering 票的工作，不是 feature flag 可以免費達成。
- Cargo features 是 additive、沒有互斥；要把兩套 UI 分開，只能靠 feature-gated 編譯（一次只開一套）或兩個 binary／workspace。即使編譯時只開其中一套，Cargo 的解析與鎖檔仍包含另一套的套件（本票的 optional 測試顯示，即使只開 egui feature，鎖檔仍含 gpui），而 released 0.3.0 的 `gpui_platform` 衝突仍然要先解掉。
- 本票沒有量到並存 binary 的大小或編譯時間。單純 gpui-only 的冷建置在 `-j 8` 下被 OOM 終止（見第 3.4 節），並存兩套的資源需求更高；prototype 階段應使用較低並行度或共享 target cache。
- 結論：技術上可以並存（避開 `gpui_platform` 或等修正），但這不是「加一個 dependency」的成本；如果要並存，建議把兩套 UI 的建置當兩個 profile／兩個 binary 來規劃，並把 `gpui_platform` 的 pin 例外記錄下來。

---

## 6. Cargo.lock 與唯讀 `CARGO_HOME`

- 本專案的 `Cargo.lock` 有 470 個 `[[package]]`（包含所有 target 的依賴）；加入 gpui 後，本票 scratch 的兩套 UI 圖是 726 個。差異主要是 wgpu 31、font/text、Windows/wasm 的 target-specific 依賴與大量新 crate。`Cargo.lock` 是 git 追蹤的（`git ls-files Cargo.lock` 有它），新增依賴後要 commit。
- gpui 相關 crates 彼此 pin `=0.3.0`（`gpui_platform_linux` 對 `gpui`、`gpui_renderer_wgpu` 對 `gpui` 等都是），所以 Cargo.toml 只要 top-level 用 `=0.3.0` 就會鎖住同版本；但 transitive 仍然由 `Cargo.lock` 鎖。使用 git rev 時，Cargo 會在 `CARGO_HOME/git/` 存 repo，`Cargo.lock` 會記錄 source＋rev。
- 本機環境（[`docs/agents/environment.md`](../agents/environment.md#L13)）：`~/.cargo` 唯讀、`CARGO_TARGET_DIR` 預設也是唯讀，cargo 要在 `CARGO_HOME` 下載新 crate／索引與 git checkout，會以 `Read-only file system (os error 30)` 失敗。現行 [`scripts/check.sh`](../../scripts/check.sh#L39) 會在 `CARGO_HOME` 或 target dir 不可寫時把它們指到 `.worktrees/_scratch/cargo-home`／`target-shared`；這足以應付新依賴，但第一次需要網路（或預先塞好的 cache），且 scratch 會變大。本票的 scratch 自己的一份新 `CARGO_HOME` 在下載 gpui 相關 crate 後約 1.3 GB。
- 如果用 git rev（本票建議的候選），唯讀 `CARGO_HOME` 的問題不只在 crates.io 下載，還包括 git clone／checkout；離線建置必須先有完整的 registry 與 git cache。若要把建置變成完全離線／可重現，只能 vendor（見第 8 節），這與現行 scratch cache 的作法不同。
- 現行 `scripts/check.sh` 的 cargo 命令**沒有** `--locked`；依賴變更後 gate 有可能默默更新 `Cargo.lock`。若接受 gpui 並要依靠鎖檔重現，建議在變更 Cargo.toml 的那個 ticket 決定是否在 gate 與 CI 加上 `--locked`。
- `Cargo.lock` 會包含 Windows、macOS、wasm 等所有 target 的依賴（例如這個 pin 衝突就來自 wasm 的 `gpui_platform_web`）；因此“Linux 上能解析”不代表「只加 Linux 依賴」。這也是 `[patch]` 或 direct platform crates 這類繞法要小心的地方。

---

## 7. 封裝與 CI

- [`packaging/image-viewer.desktop`](../../packaging/image-viewer.desktop) 的欄位（`Exec`、`Icon`、`MimeType`、`StartupWMClass` 等）與 xtask 的 MIME 清單都是 UI 框架無關的；GPUI 不改 desktop entry、MIME 登錄、icon、`cargo xtask install`／`uninstall` 的檔案配置。`install` 仍然只是 build release、複製 binary／desktop／icon、呼叫 `update-desktop-database`／`gio mime`（沒有新增檔案型別）。
- 唯一要主動做的是 `StartupWMClass=image-viewer`（[desktop:9](../../packaging/image-viewer.desktop#L9)）：GPUI 的 `WindowOptions` 有 `app_id`（預設 `None`）與 `Window::set_app_id`，Linux X11 會用它設 `WM_CLASS`、Wayland 會用它設 `xdg_toplevel.app_id`。本專案目前的開窗程式沒有明確設定 app id；遷移到 gpui 時若不在開窗時設 `app_id = "image-viewer"`，桌面環境可能認不出這個視窗屬於 desktop entry（特別是 Wayland 的 desktop-file match；X11 的 WM_CLASS）。這是實作時的一個明確要求，不是阻礙。
- docs CI（[`.github/workflows/docs.yml:22`](../../.github/workflows/docs.yml#L22)）只跑 `python3 scripts/check-docs.py`。增加一份研究筆記只需要通過它的連結／表格／分支路徑檢查，不需要系統套件或 cargo；本票已在本機跑過這個檢查。目前 repo 沒有 build／test CI job；因此 gpui 不會弄壞 CI，但也沒有 CI 會替你驗證 macOS／Windows／Linux 的依賴圖，這仍是本機 gate 的責任。
- 本機 gate（`scripts/check.sh`）需要新系統套件與可寫的 `CARGO_HOME`、`CARGO_TARGET_DIR`；Windows 的 `cargo xtask windows`（第 4 節）需要 shader 設定。若未來加 build CI，要同時安裝 Linux 的 dev 套件、Vulkan loader／driver（runner 未必有 GPU），並處理 `CARGO_HOME` cache；Windows job 還要處理 `fxc`／precompiled shader。這會是新的 CI 設計工作，不是目前 `docs.yml` 的小改。
- README 的「需求」與 spec §2.1／§2.3／§3.8 第 20 條要在接受 gpui 前更新；`docs/agents/environment.md` 也可能要補 libxkbcommon／libxcb／Windows shader 的環境事實。這些是文件變更，本票不修改。
- `cargo shot` 的 debug capture 是 eframe／egui 的 viewport 截圖實作；遷移後要另做等價物。它是測試工具，不是封裝欄位，但會影響 `cargo shot`／acceptance 的截圖流程，屬於後續 UI／測試票。

---

## 8. 候選版本策略與維護成本

| 候選 | 取得方式 | 優點 | 成本／風險 |
| --- | --- | --- | --- |
| **A. crates.io exact pin 0.3.0** | `gpui = "=0.3.0"`、`gpui_platform = "=0.3.0"`（或 direct platform crates）＋提交 `Cargo.lock` | 不需要 git source；crates.io／權限模型單純；與公布版本一致；Apache-2.0 | 沒有 #567：0.3.0 的 `gpui_platform` 會因 `unicode-properties` 而與 egui 0.38 衝突；Windows release cross build 因 shader 而失敗；沒有 patch／LTS；下一個修正要等 release。使用 direct platform crates 可換取並存，但 Windows 仍需手動 shader |
| **B. 官方 git rev `1d0324f0`（或之後含相同修正的 rev）** | 全部 gpui crates 用同一個 `git`＋`rev`；提交 `Cargo.lock` | 目前同時有 #567 的 unicode 修正與 #558 的 shader digest 支援；與上游開發同步；rev 不可變 | 需要網路／可寫 `CARGO_HOME/git`；main 每天變、pre-1.0 breaking；不是 release，升級要讀 history；要 vendor 對應 shader 或下載 GitHub release；版本號仍是 0.3.0，容易被誤認為已發布內容 |
| **C. `gpui-ce` 0.3.0／main 0.4.0** | 套件名稱換成 `gpui-ce`；main 要 git rev | Apache-2.0；自己的 release／CI；MSRV 1.95；社群維護 | API 已與官方分化（AppContext、Parley／Fontique、型別與建構子）；上游 Zed 不測它；release 也稀疏；要先重做 API 研究；仍可能帶同樣的 C 函式庫。除非官方被證實卡死，否則不建議 |
| **D. Vendor／本地 patch** | `cargo vendor` 或把 gpui workspace 放進 repo／patch `gpui_platform_web` | 可完全離線；可把 unicode pin、shader build script 等問題直接修掉；不受上游改名影響 | 體積大、更新全手動、要自己跟 security／API 修正；license 檔要一併保留；對單人專案的維護成本最高。只適合作為臨時 patch（例如只 patch `gpui_platform_web` 一個 crate） |
| **E. `gpui-pre` snapshot** | 不同套件名稱的週更 snapshot | 可較早看到 main 的變化 | 已停止（推論）、沒有 semver、套件名／依賴樹不同；不是長期版本。不列為候選 |
| **等待下一個 crates.io release** | 先不改產品，等官方含 #567／#558 的版本 | 回到 A 的乾淨 exact pin，且不需 local patch／git | 沒有公布日期；等不到就得選 B 或 D。期間可以先做 prototype 驗證環境 |

- **建議**：先以 B（pin 1d0324f0 + 對應 shader）做 prototype／可行性驗證，等含 #567／#558 的官方 release 出現後再評估改 A。如果團隊決定不允許 git source／不允許並存，可以考慮 A 或等待；但不應在未解決 shader 與 C 連結契約前把 0.3.0 寫進實作規格。
- 不論哪個候選，Cargo.toml 用 exact pin、提交 `Cargo.lock`、把升級做成一個獨立 ticket；gpui 的 pre-1.0 政策下，`cargo update` 不應順手跨版本。
- 上游 README 另外列出數個建議的 `[patch.crates-io]`（calloop、khronos-egl、windows-capture、wasm_thread）；本票沒有啟用它們。若要用，這些 git dependency 會再增加唯讀 `CARGO_HOME` 與供應鏈的維護面，應逐項確認必要再採用。

---

## 9. 未驗證、推論與風險

- **未完成 gpui 的連結與執行**：本票只做到 `cargo metadata`、部分 `cargo build`（OOM 中止）與 build script 重現；沒有 gpui binary 的 `ldd`、沒有跑 GUI、沒有 WSLg 畫面、沒有 Windows 建置。C 連結結論來自原始碼／feature 解析與上游 CI 套件，不是最終 binary 觀測。
- **Windows 交叉建置**：本票沒有執行 `cargo xtask windows`。已確認的是 0.3.0 release cross build 會因 shader panic；有 shader 之後 GNU target 是否完整可用，未驗證。
- **gpui-pre 停止**：依據是最後一次 2026-12-07、Zed 在 12-09 移除 monorepo 的 crates/gpui、之後沒有新 snapshot；沒有上游公告。
- **相依套件 license**：只做 `cargo metadata` 的 license 欄位統計，沒有讀每個 crate 的 LICENSE，也沒有做 cargo-about／法律審查。
- **版本節奏**：下一個 crates.io release 的版本號、日期與是否包含 #567／#558 未知；Zed 的 pin 也可能再變。
- **相容性**：上游宣稱沒有 MSRV；本票只確認 1.100.1 能滿足 manifest 宣告的 rust_version，沒有完整 build 來證明未來 commit。`gpui-ce` 的 1.95 只讀了 manifest，未 build。
- **建置成本**：只有 gpui-only 的 `-j 8` OOM 觀測，沒有 compile time／binary size；並存兩套的編譯記憶體、時間與 binary 增量未知。
- **`app_id`／StartupWMClass**：已查 API 與 Linux 設定路徑，但沒有在 gpui 視窗上實際測桌面環境比對。
- **C 系統套件**：文件清單的 pkg-config 模組本機都有；CI 特有的 XCB extension 套件沒有，且未驗證全部是否必要。OOM 可能是冷建置加上同時其他工作的結果，不能直接當成最低需求。

---

## 10. 本票實際執行

- 執行 [`scripts/env-probe.sh`](../../scripts/env-probe.sh)：rustc 1.100.1、x86_64-pc-windows-gnu target、mingw gcc／strip、`/dev/dri` 缺席、WSLg、唯讀 cargo home（2026-12-15）。
- crates.io API：查 `gpui`、`gpui_platform`、`gpui-pre`、`gpui-ce`、`zed-font-kit` 的版本、日期、license、rust_version、dependencies；GitHub API／raw：查 `zed-industries/gpui`／`zed` 的 repo、tag、commit、release asset、CI action、docs；下載對應 crate tarball 讀 manifest／`build.rs`／`#[link]`。
- 在 scratch 建了數個解析探針（只有 dummy `main.rs`，沒有產品程式碼）：egui-only、gpui-only、兩套＋`gpui_platform`、兩套＋direct platform crates、feature-gated optional 的兩套。使用 scratch 內可寫的 `CARGO_HOME` 跑 `cargo metadata --format-version 1`（部分加 `--filter-platform x86_64-unknown-linux-gnu`），得到第 5 節／第 6 節的套件數與第 5.1 節的解析失敗。
- 真正編譯嘗試：gpui-only 的最小 crate，`CARGO_HOME`／`CARGO_TARGET_DIR` 都在 scratch，`cargo build -j 8`；編到 269 個 crate 被 kernel OOM killer 終止。沒有最終 binary。
- 把 `gpui_renderer_d3d11` 0.3.0 的 `build.rs` 以 `rustc --edition 2024` 編譯後，在 `CARGO_CFG_TARGET_OS=windows`、無 debug assertions、無 `GPUI_SHADERS_DIR` 下執行，重現了第 4 節的 panic。
- `pkg-config --modversion` 查 fontconfig／freetype2／wayland-client／xkbcommon／xkbcommon-x11／xcb／vulkan／egl；用 `ldd` 看 shared target 中既有的 release binary；用 `cargo metadata` 比對現行專案（`--locked`）與 scratch 的 feature 啟用（例如 x11rb 的 `dl-libxcb`、fontique 的 `fontconfig-dlopen`）。
- 沒有執行：`cargo xtask windows`、gpui 的最終 link、任何 GUI／`cargo shot`、`cargo test`；也沒有修改產品程式碼。

---

## 11. 主要來源

- GPUI 官方 repo：<https://github.com/zed-industries/gpui>；README（pre-1.0／無 MSRV）：<https://github.com/zed-industries/gpui/blob/v0.3.0/README.md>
- GPUI 0.3.0 manifest：<https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui/Cargo.toml>；`gpui_platform`：<https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform/Cargo.toml>；Linux：<https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/Cargo.toml>；Windows：<https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_windows/Cargo.toml>
- 上游 Linux／Windows 文件：<https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/platforms/linux.md>、<https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/platforms/windows.md>、安裝：<https://github.com/zed-industries/gpui/blob/v0.3.0/docs/src/installation.md>
- Linux CI 套件：<https://github.com/zed-industries/gpui/blob/v0.3.0/.github/actions/linux-deps/action.yml>；release 流程：<https://github.com/zed-industries/gpui/blob/main/RELEASING.md>；rust-toolchain：<https://github.com/zed-industries/gpui/blob/v0.3.0/rust-toolchain.toml>
- crates.io：<https://crates.io/crates/gpui>、<https://crates.io/crates/gpui_platform>、<https://crates.io/crates/gpui-pre>、<https://crates.io/crates/gpui-ce>、<https://crates.io/crates/zed-font-kit>
- unicode-properties 衝突：issue <https://github.com/zed-industries/gpui/issues/565>、commit <https://github.com/zed-industries/gpui/commit/caca30157250c60601844cf71fe7319fc75059d8>；`gpui_platform_web` v0.3.0 manifest：<https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_web/Cargo.toml>
- D3D11 shader build script：<https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_d3d11/build.rs>；對應 shader release：<https://github.com/zed-industries/gpui/releases/tag/shaders-d3d11-db270063d381>；#558 commit：<https://github.com/zed-industries/gpui/commit/1d0324f0ad2f57579df13f097c7cf337ffb16bc5>
- Zed 的 gpui 依賴：<https://github.com/zed-industries/zed/blob/main/Cargo.toml#L507>；Zed 的遷移 commit：<https://github.com/zed-industries/zed/commit/2b464f8cac9596dbcd4179fdca4b08b61b1c5040>；Zed license 說明：<https://github.com/zed-industries/zed/blob/main/README.md>
- `gpui-ce`：<https://github.com/gpui-ce/gpui-ce>、CHANGELOG：<https://github.com/gpui-ce/gpui-ce/blob/main/CHANGELOG.md>、main manifest：<https://github.com/gpui-ce/gpui-ce/blob/main/crates/gpui/Cargo.toml>
- 連結行為：xkbcommon <https://docs.rs/crate/xkbcommon/0.8.0/source/src/xkb/ffi.rs>、xkbcommon-x11 <https://docs.rs/crate/xkbcommon/0.8.0/source/src/xkb/x11/ffi.rs>、x11rb <https://docs.rs/crate/x11rb/0.13.1/source/src/xcb_ffi/raw_ffi/ffi.rs>、wayland-sys <https://docs.rs/crate/wayland-sys/0.31.11/source/build.rs>
- 本專案契約：<https://github.com/kotone-mygo/image-viewer/blob/main/docs/spec/v1.md>、ADR-0004：<https://github.com/kotone-mygo/image-viewer/blob/main/docs/adr/0004-egui-eframe-wgpu.md>、ADR-0005：<https://github.com/kotone-mygo/image-viewer/blob/main/docs/adr/0005-windows-test-build.md>
