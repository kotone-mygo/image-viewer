#!/usr/bin/env bash
# Drive the Windows test build from WSL (ADR-0005).
#
#   scripts/win.sh run [ARGS...]   start the delivered exe; stops the old copy
#   scripts/win.sh stop            close it gracefully (state and log flush)
#   scripts/win.sh log [N]         last N log lines, ANSI stripped
#   scripts/win.sh shot [NAME]     capture its window, print the WSL path
#
# The exe is a test build with state under D:\temp\image-viewer. /mnt/c and
# /mnt/d are read-only from WSL, so PowerShell does every write.
set -euo pipefail

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
exe='D:\dev\image-viewer\image-viewer.exe'
root='/mnt/d/temp/image-viewer'
log="$root/state/log/latest.log"

usage() {
  sed -n '2,8p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

ps() {
  # Captured output stays UTF-8; \r from PowerShell is dropped.
  powershell.exe -NoProfile -NonInteractive -Command "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $1" 2>&1 | tr -d '\r'
}

ps_quote() {
  local quoted=${1//\'/\'\'}
  printf "'%s'" "$quoted"
}

strip_ansi() {
  sed -e 's/\x1b\[[0-9;]*m//g'
}

stop_process() {
  ps '$p = Get-Process -Name image-viewer -ErrorAction SilentlyContinue | Select-Object -First 1; if ($p) { $null = $p.CloseMainWindow(); if (-not $p.WaitForExit(3000)) { $p.Kill(); $null = $p.WaitForExit(2000) } }; "stopped"'
}

case "${1:-}" in
  run)
    shift
    stop_process >/dev/null
    # WSL does not forward its environment to Windows executables, so the
    # argument list is embedded in the command. WSL paths travel as Windows
    # paths; anything else is passed through. Start-Process joins an
    # ArgumentList with spaces, so each argument is wrapped in double quotes.
    args_ps=""
    for arg in "$@"; do
      if [ -e "$arg" ]; then arg=$(wslpath -w "$arg"); fi
      args_ps+="'\"$arg\"',"
    done
    args_ps=${args_ps%,}
    ps "
      \$arguments = @($args_ps)
      if (\$arguments.Count -eq 0) { Start-Process -FilePath $(ps_quote "$exe") }
      else { Start-Process -FilePath $(ps_quote "$exe") -ArgumentList \$arguments }
      \$process = \$null
      for (\$i = 0; \$i -lt 40; \$i++) {
        Start-Sleep -Milliseconds 250
        \$process = Get-Process -Name image-viewer -ErrorAction SilentlyContinue | Select-Object -First 1
        if (\$process -and \$process.MainWindowTitle) { break }
      }
      if (-not \$process) { 'no-process'; exit 1 }
      Start-Sleep -Milliseconds 500
      'pid=' + \$process.Id + ' title=' + \$process.MainWindowTitle + ' responding=' + \$process.Responding
    "
    sleep 1
    if [ -f "$log" ]; then
      echo
      echo "log ($log):"
      strip_ansi <"$log" | tail -n 6
    fi
    ;;
  stop)
    stop_process
    ;;
  log)
    lines=${2:-20}
    if [ ! -f "$log" ]; then
      echo "win: no log at $log" >&2
      exit 1
    fi
    strip_ansi <"$log" | tail -n "$lines"
    ;;
  shot)
    name=${2:-win}
    case "$name" in
      *[!A-Za-z0-9._-]*)
        echo "win: name may contain only A-Za-z0-9._-" >&2
        exit 2
        ;;
    esac
    script_win=$(wslpath -w "$script_dir/win-shot.ps1")
    if ! out=$(powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass \
      -File "$script_win" -Name "$name" 2>&1); then
      printf '%s\n' "$out" | tr -d '\r' >&2
      exit 1
    fi
    out=$(printf '%s' "$out" | tr -d '\r')
    win_path=${out%%|*}
    size=${out##*|}
    printf 'shot: %s (%s)\nwsl:  %s\n' "$win_path" "$size" "$(wslpath -u "$win_path")"
    ;;
  *)
    usage
    exit 2
    ;;
esac
