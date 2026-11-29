#!/usr/bin/env bash
set -euo pipefail
# The smoke uses an isolated Xvfb display with one application window.
window=$(xwininfo -root -tree | awk '/"Viscosity Code"/ && !seen++ {print $1}')
test -n "$window" || { echo 'No Viscosity Code window on the smoke display' >&2; exit 1; }
xwd -silent -id "$window" | convert xwd:- "$1"
test "$(identify -format '%k' "$1")" -gt 1 || {
  echo 'The native capture was a blank frame' >&2
  exit 1
}
