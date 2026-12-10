#!/usr/bin/env bash
# Print the machine facts that docs/agents/environment.md refers to.
# Probe-only: reads and writes nothing outside a throwaway probe file.
set -u

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(git -C "$script_dir/.." rev-parse --show-toplevel 2>/dev/null || pwd)
scratch="$repo/.worktrees/_scratch"
home=${HOME:-/root}

have() { command -v "$1" >/dev/null 2>&1 && echo present || echo missing; }
size() { [ -e "$1" ] && du -sh "$1" 2>/dev/null | cut -f1 || echo absent; }
dir_writable() {
  local dir=$1
  while [ ! -e "$dir" ] && [ "$dir" != / ]; do dir=$(dirname "$dir"); done
  [ -w "$dir" ]
}

printf '# env-probe %s\n' "$(date -Iseconds)"
printf 'repo:        %s\n' "$repo"
printf 'os:          %s (%s)\n' "$(. /etc/os-release 2>/dev/null && printf '%s' "${PRETTY_NAME:-unknown}")" "$(uname -r)"
printf 'wsl:         %s\n' "$(grep -qiE 'microsoft|wsl' /proc/version 2>/dev/null && echo yes || echo no)"
printf 'display:     DISPLAY=%s WAYLAND_DISPLAY=%s\n' "${DISPLAY:-}" "${WAYLAND_DISPLAY:-}"
printf 'gpu:         /dev/dri %s\n' "$([ -d /dev/dri ] && echo present || echo absent)"
printf 'rust:        %s; %s\n' "$(rustc --version 2>/dev/null || echo 'rustc missing')" "$(cargo --version 2>/dev/null || echo 'cargo missing')"

# Windows test build (ADR-0005): the cross target, the mingw tools, and
# whether WSL can write the Windows disks at all.
if rustup target list --installed 2>/dev/null | grep -qx x86_64-pc-windows-gnu; then
  win_target=installed
else
  win_target=missing
fi
printf 'win-target:  x86_64-pc-windows-gnu %s\n' "$win_target"
printf 'tool:        %-24s %s\n' x86_64-w64-mingw32-gcc "$(have x86_64-w64-mingw32-gcc)"
printf 'tool:        %-24s %s\n' x86_64-w64-mingw32-strip "$(have x86_64-w64-mingw32-strip)"
for mount in /mnt/c /mnt/d; do
  [ -d "$mount" ] || continue
  if [ -w "$mount" ]; then state=writable; else state=read-only; fi
  printf 'win-mount:   %-24s %s\n' "$mount" "$state"
done

# ~/.cargo may be a read-only mount: probe with a real write, not a mode bit.
if [ -d "$home/.cargo" ] && touch "$home/.cargo/.probe.$$" 2>/dev/null; then
  rm -f "$home/.cargo/.probe.$$"
  printf 'cargo-home:  %s writable\n' "$home/.cargo"
else
  printf 'cargo-home:  %s read-only -> CARGO_HOME=%s\n' "$home/.cargo" "$scratch/cargo-home"
fi
# The harness presets CARGO_TARGET_DIR, and that cache can be read-only too.
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  if dir_writable "$CARGO_TARGET_DIR"; then state=writable; else state="read-only -> $scratch/target-shared"; fi
  printf 'target-dir:  %s %s\n' "$CARGO_TARGET_DIR" "$state"
else
  printf 'target-dir:  unset (cargo uses target/)\n'
fi
printf 'scratch:     %s (%s); cargo-home %s; target-shared %s; crates %s\n' \
  "$scratch" "$(size "$scratch")" \
  "$(size "$scratch/cargo-home")" "$(size "$scratch/target-shared")" \
  "$(find "$scratch/crates" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | wc -l) dirs"

for tool in pdftoppm pdfinfo ffmpeg gst-launch-1.0 magick convert; do
  printf 'tool:        %-16s %s\n' "$tool" "$(have "$tool")"
done
for pc in poppler libheif gstreamer-1.0; do
  if command -v pkg-config >/dev/null 2>&1; then
    pkg-config --exists "$pc" 2>/dev/null && state=yes || state=no
  else
    state='pkg-config missing'
  fi
  printf 'pkg-config:  %-16s %s\n' "$pc" "$state"
done

printf 'note:        a bash call has its own /tmp; the file tools see a different one. Use %s for anything that must survive a call.\n' "$scratch"
