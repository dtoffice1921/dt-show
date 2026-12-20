#!/usr/bin/env bash
# Prints the size of each part of the Mac build and fails when the DMG is over
# budget (default 10 MiB). Run after macos/build-app.sh. In CI the table also goes
# to the job summary.
set -euo pipefail
cd "$(dirname "$0")/.."

BUDGET=${DT_SHOW_DMG_BUDGET:-10485760}
APP="target/macos/DT Show.app"
DMG=$(ls target/macos/*.dmg | head -1)

size() { stat -f%z "$1"; }
mb() { awk -v b="$1" 'BEGIN { printf "%.2f MB", b / 1048576 }'; }

{
  echo "| Part | Size |"
  echo "|---|---|"
  for arch in aarch64 x86_64; do
    bin="target/$arch-apple-darwin/release/dt-show"
    echo "| dt-show ($arch) | $(mb "$(size "$bin")") |"
  done
  echo "| dt-show (universal) | $(mb "$(size "$APP/Contents/MacOS/dt-show")") |"
  echo "| DT Show.app | $(mb "$(($(du -sk "$APP" | cut -f1) * 1024))") |"
  echo "| $(basename "$DMG") | $(mb "$(size "$DMG")") (budget $(mb "$BUDGET")) |"
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"

if [ "$(size "$DMG")" -gt "$BUDGET" ]; then
  echo "DMG is over budget. See .claude/skills/size-and-performance/SKILL.md" >&2
  exit 1
fi
