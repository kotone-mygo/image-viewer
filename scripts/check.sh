#!/usr/bin/env bash
# This repo's gates: formatting, lints, tests and docs (spec §8.1).
#
#   scripts/check.sh          # full gate
#   scripts/check.sh --fast   # fmt + docs only; used by .githooks/pre-commit
#
# Every cargo command names the workspace: `xtask` is a workspace member but
# not a default member, so `--all-targets` alone never checks it.
set -euo pipefail

root=$(git -C "$(dirname "${BASH_SOURCE[0]}")/.." rev-parse --show-toplevel)
cd "$root"
scratch="$root/.worktrees/_scratch"
mkdir -p "$scratch"

fast=0
for arg in "$@"; do
  case "$arg" in
    --fast) fast=1 ;;
    -h | --help)
      sed -n '2,8p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "check: unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

# `~/.cargo` is read-only here and the harness presets CARGO_TARGET_DIR to a
# read-only cache. Point both inside the repo when the current value cannot be
# written, so a fresh session runs the gate without exports.
writable() {
  local dir=$1
  while [ ! -e "$dir" ] && [ "$dir" != / ]; do dir=$(dirname "$dir"); done
  [ -w "$dir" ]
}
if ! writable "${CARGO_HOME:-$HOME/.cargo}"; then
  export CARGO_HOME="$scratch/cargo-home"
  echo "check: CARGO_HOME -> ${CARGO_HOME#"$root"/}"
fi
if [ -n "${CARGO_TARGET_DIR:-}" ] && ! writable "$CARGO_TARGET_DIR"; then
  export CARGO_TARGET_DIR="$scratch/target-shared"
  echo "check: CARGO_TARGET_DIR -> ${CARGO_TARGET_DIR#"$root"/}"
fi

show_log() {
  local file=$1 lines
  lines=$(wc -l <"$file")
  if [ "$lines" -le 80 ]; then
    cut -c1-400 "$file"
  else
    cut -c1-400 "$file" | sed -n '1,50p'
    printf '… %s lines omitted; full log: %s\n' "$((lines - 80))" "${file#"$root"/}"
    cut -c1-400 "$file" | tail -n 30
  fi
}

run() {
  local label=$1 log
  shift
  log="$scratch/check-$label.log"
  printf 'check: %-6s ' "$label"
  if "$@" >"$log" 2>&1; then
    echo ok
  else
    echo FAIL
    show_log "$log"
    exit 1
  fi
}

run fmt cargo fmt --check
if [ "$fast" -eq 0 ]; then
  run clippy cargo clippy --workspace --all-targets --quiet -- -D warnings
  run test cargo test --workspace --quiet
fi
run docs python3 scripts/check-docs.py
echo "check: all gates passed"
