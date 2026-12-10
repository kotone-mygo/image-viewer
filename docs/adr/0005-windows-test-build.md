# Windows 測試建置：交叉編譯、狀態集中、不是第二個平台

WSLg 的缺口（軟體 Vulkan、收不到拖放、沒有原生檔案對話框、沒有真 GPU）讓「這個 app 在真桌面上是什麼樣子」一直沒有答案，而作者手邊就有一台 Windows 11 主機（同一台機器的 WSL 宿主）。於是把 Windows 限定成**測試建置**：用 WSL 既有的 `x86_64-pc-windows-gnu` 目標交叉編譯，把 exe 交給 Windows 主機手動 smoke。它**不是**支援平台：不出安裝檔、不簽章、不加入 release gate，Windows 壞掉不阻塞 Linux v1；spec §2.1 的作業系統列仍是 Linux，只多一列把測試建置標成「不是支援平台」。檢視器的平台分支只有兩處：`src/app/engine.rs` 的檔案模式（Unix 保留來源 mode，其他平台 no-op）與 `src/settings/mod.rs` 的路徑（Windows 全部集中在 `D:\temp\image-viewer`），兩者都不碰 `core`／`decode`／`render`；`xtask` 另有一處只在 Linux 讀 `/proc` 的 bench 分支。交付走 `cargo xtask windows`：建置、`strip`、經 `\\wsl.localhost` 複製到 `D:\dev\image-viewer`。

## Considered Options

- **Windows 原生 MSVC**：工具鏈最像「真的 Windows 應用」，但要先在 Windows 裝 rustup（約 1.8 GB），而 repo 在 ext4、Windows 只能經 9p `\\wsl.localhost` 讀，冷建置會慢到失去「可重複」的價值；把樹搬進 `C:` 又得先處理未推送的 commit。
- **`cargo-xwin`（MSVC 交叉）**：需要可寫的 `RUSTUP_HOME` 與約 1.8 GB 的 MSVC std；這台機器的 `~/.rustup` 唯讀，等於要解同一個安裝問題。
- **一次性產出 exe**：最快，但每次測試都要重來，也無法記錄做法，spec §2.1「Windows 不建置」的矛盾還在。
- **Windows 升為支援平台**：要決定 `%APPDATA%` 與便攜模式之爭、隱藏屬性、exe 圖示、檔案關聯、安裝流程，acceptance 也要全面重跑，工作量接近再造一個 v1.1 平台。

## Consequences

- `eframe` 的 `wayland`／`x11` features 在 Windows 上是惰性的（winit 用 `cfg(all(unix, …))` 圈住相關依賴），所以 `Cargo.toml` **不**加 target 分支；看到這兩個 feature 就以為它們會拖垮 Windows 建置是錯的。
- exe 是 CUI（沒有 `windows_subsystem = "windows"`）：會有主控台黑框，換來 `--help` 與 panic 訊息可見。圖示與黑框留給「Windows 真的變成支援平台」那天。
- 狀態路徑是硬編碼的 `D:\temp\image-viewer`，不是平台慣例；`Paths::home` 這個欄位在 Windows 上是它的上層 `D:\temp`（對話框起點與另存預設值），語意因此偏離「使用者家目錄」。這是暫時決定：正式化時要換成 `%APPDATA%`／`%LOCALAPPDATA%`，並改 spec §3.6。
- 隱藏檔仍只認 dotfile，不讀 `FILE_ATTRIBUTE_HIDDEN`；Windows 上那個開關幾乎無效，記在 spec §2.8。
- `/mnt/c`、`/mnt/d` 在 WSL 內是唯讀掛載，交付只能由 Windows 端讀 `\\wsl.localhost`；`cargo xtask windows` 因此用 `wslpath` 加 PowerShell 複製。
- 這次拿得到的證據是 adapter 事實（`wgpu adapter` 日誌）與 CPU bench；GPU 計時沒有量，而且 `bench` 本身是 CPU-only、`cpu`／`ram` 兩行在 Windows 會缺席（讀 `/proc`）。8192 的 texture 上限代表 **Tile** fallback 沒有被觸發，那條路徑仍只有 WSLg 的 downlevel 證據。真 GPU baseline 仍是 spec §7.2 #1、#23。
- 驗證機是 Windows 11 26200（x64）＋ MSVC Build Tools 2022；沒有 Windows Rust 工具鏈，所以「原生建置」這條路至少要先裝 rustup 才走得通。
