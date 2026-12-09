# Environment facts

This repo runs on one machine, and several of its constraints are invisible until something fails. Run `scripts/env-probe.sh` (one bash call) for the current versions, tool set and scratch paths; treat that output as the source of truth instead of copying numbers into docs or manifests.

## Only WSLg, no desktop

WSL2 with WSLg: windows are WSLg surfaces served through its Wayland and X11 sockets, not a desktop session. There is no file manager and no `xdg-open`, and the Wayland path cannot receive drag-and-drop (ADR-0004). Acceptance items that need a file manager or a native X11 session cannot be verified end-to-end here; keep them in the spec's unverified list and out of the release gate.

## No GPU

`/dev/dri` is absent, so wgpu selects lavapipe (software Vulkan) and logs `Software rasterizer detected`. That warning is expected, not a bug. Timings from this machine are not release numbers; the spec already treats the WSL baseline as a target rather than a gate.

## Cargo is read-only

`~/.cargo` is read-only under the file sandbox. Cargo fails with `Read-only file system (os error 30)` until `CARGO_HOME` points inside the repo:

```sh
export CARGO_HOME="$PWD/.worktrees/_scratch/cargo-home"
```

`.worktrees/_scratch/` also holds the shared build cache (`target-shared`), the CARGO_HOME registry with unpacked crate sources (`cargo-home/registry/src/`) and a few hand-extracted crates (`crates/`). It is local, git-ignored and expensive to rebuild: check an API against the unpacked source instead of guessing, and treat a missing directory as a cold build.

## /tmp is not shared

Each bash call gets its own `/tmp`, and the file tools (`read`/`write`/`edit`) see a different one, so a path written in one bash call is gone in the next. Keep every artifact under the repo: `.worktrees/_scratch/` for scratch files and screenshots, `target/` for build output. Never hand a file between bash and the file tools through `/tmp`.

## Missing native tools

`pdftoppm`/`pdfinfo`, `ffmpeg`, `gst-launch-1.0`, ImageMagick, libheif and GStreamer are not installed; the probe reports the current set. v1 needs none of them. The PDF path (v1.1, ADR-0003) needs `poppler-utils` installed first, and the v1.1/v2 media paths cannot be exercised here until their dependencies are.

## Rust version

`rustc --version` is the truth. A dependency's `rust-version` belongs to that dependency, not to this project: do not copy one into the spec or a manifest.

## CI cannot use actions/checkout

The repository uses the sha256 object format (`git rev-parse --show-object-format`). `actions/checkout` initialises a sha1 repository and the job dies with `mismatched algorithms: client sha1; server sha256`, so `.github/workflows/docs.yml` clones with plain `git clone` and then fetches all branch heads for the branch-path check.

## Seeing the window

The agent cannot see the WSLg window, so the app has to photograph itself. eframe exposes `egui::Context::request_screenshot`; save a PNG under `.worktrees/_scratch/shots/` and read it with `read_image`. Capture one region at a time at the size you need; each full-window image is expensive to read.
