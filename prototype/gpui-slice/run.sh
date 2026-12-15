#!/usr/bin/env bash
# Throwaway launcher for the GPUI vertical-slice prototype.
# Usage: prototype/gpui-slice/run.sh [IMAGE-OR-SAMPLE-DIR]
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
common_git=$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)
main_repo=$(cd "$(dirname "$common_git")" && pwd)

# Reuse the gpui probe dependencies built by the wayfinder research tickets.
# Use the matching cargo home and target dir together: mixing them makes Cargo
# treat every dependency as a new build.
scratch_home="$main_repo/.worktrees/_scratch/cargo-home"
scratch_target="$main_repo/.worktrees/_scratch/wayfinder/gpui-platform/target"
if [ -d "$scratch_home" ] && [ -d "$scratch_target" ]; then
  export CARGO_HOME="$scratch_home"
  export CARGO_TARGET_DIR="$scratch_target"
else
  mkdir -p "$main_repo/.worktrees/_scratch"
  export CARGO_HOME="${CARGO_HOME:-$main_repo/.worktrees/_scratch/gpui-slice-cargo-home}"
  export CARGO_TARGET_DIR="$main_repo/.worktrees/_scratch/gpui-slice-target"
fi

exec cargo run --manifest-path "$here/Cargo.toml" -- "$@"
