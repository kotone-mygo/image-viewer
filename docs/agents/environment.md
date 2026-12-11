# Environment facts

This repo runs on one machine, and several of its constraints are invisible until something fails. Run `scripts/env-probe.sh` (one bash call) for the current versions, tool set and scratch paths; treat that output as the source of truth instead of copying numbers into docs or manifests.

## Only WSLg, no desktop

WSL2 with WSLg: windows are WSLg surfaces served through its Wayland and X11 sockets, not a desktop session. There is no file manager and no `xdg-open`, and the Wayland path cannot receive drag-and-drop (ADR-0004). Acceptance items that need a file manager or a native X11 session cannot be verified end-to-end here; keep them in the spec's unverified list and out of the release gate.

## No GPU

`/dev/dri` is absent, so wgpu selects lavapipe (software Vulkan) and logs `Software rasterizer detected`. That warning is expected, not a bug. Timings from this machine are not release numbers; the spec already treats the WSL baseline as a target rather than a gate.

## Cargo is read-only

`~/.cargo` is read-only under the file sandbox, and the harness presets `CARGO_TARGET_DIR` to a read-only cache (`~/.cache/<profile>-target`). Cargo fails with `Read-only file system (os error 30)` on `CARGO_HOME`, or on `.cargo-build-lock` when the target dir is the problem, until both point inside the repo:

```sh
export CARGO_HOME="$PWD/.worktrees/_scratch/cargo-home"
export CARGO_TARGET_DIR="$PWD/.worktrees/_scratch/target-shared"
```

`scripts/check.sh` sets both exports itself whenever the current value is unusable, so the gate runs in a fresh session without them.

`.worktrees/_scratch/` also holds the shared build cache (`target-shared`), the CARGO_HOME registry with unpacked crate sources (`cargo-home/registry/src/`) and a few hand-extracted crates (`crates/`). It is local, git-ignored and expensive to rebuild: check an API against the unpacked source instead of guessing, and treat a missing directory as a cold build.

## /tmp is not shared

Each bash call gets its own `/tmp`, and the file tools (`read`/`write`/`edit`) see a different one, so a path written in one bash call is gone in the next. Keep every artifact under the repo: `.worktrees/_scratch/` for scratch files and screenshots, `target/` for build output. Never hand a file between bash and the file tools through `/tmp`.

## Native tools

`poppler-utils 26.01.0` (`/usr/bin/pdftoppm`, `/usr/bin/pdfinfo`) and `nasm 3.01` are installed (2026-12-10); the PDF path can be exercised, and the default AVIF build has its assembler. `nasm` is **build-time only**: `cargo build --no-default-features` works without it (AVIF becomes `Unavailable`).

Still missing: `ffmpeg`, `gst-launch-1.0`, ImageMagick, libheif and GStreamer. v1/v1.1 need none of them; the v2 media paths cannot be exercised here until their dependencies are.

## Rust version

`rustc --version` is the truth. A dependency's `rust-version` belongs to that dependency, not to this project: do not copy one into the spec or a manifest.

## CI cannot use actions/checkout

The repository uses the sha256 object format (`git rev-parse --show-object-format`). `actions/checkout` initialises a sha1 repository and the job dies with `mismatched algorithms: client sha1; server sha256`, so `.github/workflows/docs.yml` clones with plain `git clone` and then fetches all branch heads for the branch-path check.

## Windows 測試建置

Windows 只做**測試建置**（ADR-0005）：不是支援平台，只是把手邊這台 Windows 11（26200、x64）主機當驗證用桌面，補 WSLg 的缺口（軟體 Vulkan、收不到拖放、沒有原生檔案對話框）。

- 目標與工具：`scripts/env-probe.sh` 的 `win-target`、`x86_64-w64-mingw32-gcc`、`x86_64-w64-mingw32-strip`、`win-mount` 幾行就是真相，不要抄數字。這台機器**不需要** Windows 端的 Rust；要走原生 MSVC 得先請人裝 rustup（`~/.rustup` 唯讀，這裡裝不了），而且 repo 在 ext4，Windows 只能經 9p 讀。
- 建置與交付：`cargo xtask windows`（另有 `--no-copy`、`--out DIR`）。它建 release、`strip`、用 `wslpath` 加 PowerShell 從 `\\wsl.localhost` 複製到 `D:\dev\image-viewer`。兩個 cargo 環境變數見「Cargo is read-only」。
- 交付前先關掉正在跑的檢視器：Windows 會鎖住執行中的 exe，`Copy-Item` 失敗但舊檔還在，看起來像成功。`scripts/win.sh stop` 走 `CloseMainWindow`（狀態與日誌會落地），`xtask windows` 用複製後的檔案大小比對，失敗就明講。
- `/mnt/c`、`/mnt/d` 是 9p **唯讀**掛載：WSL 不能寫進 Windows 磁碟，只能讀（讀日誌正好夠用）。交付一律由 Windows 端拉檔。
- 狀態在 `D:\temp\image-viewer\`：`config\config.toml`、`state\state.toml`、`state\log\latest.log`、`cache\thumbnails`。整個目錄刪掉就是重置。
- 啟動與看證據：`scripts/win.sh run [檔案]` 先關舊的再啟動，印 pid／視窗標題／responding 與日誌尾巴（adapter 行在裡面）；`scripts/win.sh log [N]` 去 ANSI 後取 `latest.log` 尾巴；`scripts/win.sh shot [NAME]` 把整個視窗截到 `D:\temp\image-viewer\shots\NAME.png` 並印出 WSL 路徑，直接 `read_image`。截圖經 `SetProcessDPIAware` 與 DWM 邊界，高 DPI 也是 1:1。adapter 事實是日誌裡的 `wgpu adapter` 行。
- exe 帶主控台黑框是預期的（CUI，沒有 `windows_subsystem`）；`--help` 與 panic 訊息因此看得到。
- Bench：`cargo xtask windows --bench` 會把 `xtask.exe` 一起交付、在 `D:\dev\image-viewer` 跑 `bench`，把報告寫到 `bench-windows.md` 再印出來。它是 CPU-only，`cpu`／`ram` 兩行在 Windows 缺席。
- 陷阱：從 WSL 目錄啟動 Windows 程式時，它的工作目錄是 `\\wsl.localhost\…`，任何 `/proc/…` 路徑都會被解析到 **WSL 的** `/proc`（9p 有把它暴露出來）。所以 `xtask.exe bench` 要 `Set-Location D:\…` 再跑，否則會把 WSL 的 RAM（7 GiB）印成主機的；`bench` 只在 `cfg!(unix)` 下讀 `/proc`，`cargo xtask windows --bench` 與 `scripts/win.sh` 已經處理這件事。

## Seeing the window

The agent cannot see the WSLg window, so the app photographs itself. A debug-only harness (`src/app/capture.rs`; the release build has none) screenshots the viewport and closes:

Export the two variables from "Cargo is read-only" first — `cargo shot` is a plain `cargo run` under the alias, so the outer cargo hits the same read-only paths.

```sh
cargo shot --view fit --image PATH                   # empty state when PATH is omitted
cargo shot --view actual --image PATH                # 100 %; zoom2 is 200 %
cargo shot --view crop --image PATH --crop x,y,w,h   # x,y,w,h in image pixels
cargo shot --view settings                           # also help
cargo shot --image PATH --config FILE                # seed config.toml (list position, density, …)
cargo shot --image PATH --dump-layout                # print geometry instead of guessing
```

The PNG lands in `.worktrees/_scratch/shots/<view>.png` (`--name` overrides it); read it with `read_image`. Every run starts from a clean XDG root under `.worktrees/_scratch/shot/`, so settings and recent files do not leak between shots, and the capture waits for the first rendered frame (up to ~10 s), so a failed load shoots the error screen. `cargo shot` runs xtask unoptimised and shares the debug artifacts; `cargo xtask shot` is the same tool through the release alias, about 40 s slower after an app edit. Capture one region at a time at the size you need; each full-window image is expensive to read.
