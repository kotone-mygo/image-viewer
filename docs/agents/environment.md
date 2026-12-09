# Environment facts

This repo runs on one machine, and several of its constraints are invisible until something fails. Run `scripts/env-probe.sh` (one bash call) for the current versions, tool set and scratch paths; treat that output as the source of truth instead of copying numbers into docs or manifests.

## Only WSLg, no desktop

WSL2 with WSLg: windows come from the WSLg Wayland/X11 sockets (`DISPLAY=:0`, `WAYLAND_DISPLAY=wayland-0`). There is no file manager, no desktop drag-and-drop and no native X11 session. Acceptance items that need those ("open from the file manager", "drag a file onto the window", "native X11") cannot be verified here; keep them in the spec's unverified list and out of the release gate.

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

## Seeing the window

The agent cannot see the WSLg window, so the app has to photograph itself. eframe exposes `egui::Context::request_screenshot`; save a PNG under `.worktrees/_scratch/shots/` and read it with `read_image`. Capture one region at a time at the size you need; each full-window image is expensive to read.
