#!/usr/bin/env bash
set -euo pipefail

if [[ ${1-} != --in-display ]]; then
  binary=$(realpath "${1:?Usage: desktop-smoke.sh PATH_TO_BINARY}")
  test -x "$binary"
  mkdir -p tmp/shots
  source scripts/desktop-cleanup.sh
  profile=$(mktemp -d "$PWD/tmp/desktop-smoke.XXXXXX")
  desktop_profile=$profile
  install_desktop_cleanup
  export XDG_DATA_HOME="$profile/data" XDG_CONFIG_HOME="$profile/config" XDG_CACHE_HOME="$profile/cache" XDG_RUNTIME_DIR="$profile"
  setsid node node_modules/vite/bin/vite.js --port 1420 --strictPort > tmp/desktop-smoke-vite.log 2>&1 &
  vite=$!
  desktop_groups+=("$vite")
  for attempt in {1..50}; do
    kill -0 "$vite"
    if curl -fsS -o /dev/null http://localhost:1420/ 2>/dev/null; then break; fi
    sleep 0.2
  done
  curl -fsS -o /dev/null http://localhost:1420/
  GDK_BACKEND=x11 setsid xvfb-run -a -s '-screen 0 1280x800x24' dbus-run-session -- \
    bash "$0" --in-display "$binary" > tmp/desktop-smoke-session.log 2>&1 &
  display=$!
  desktop_groups+=("$display")
  status=0
  wait "$display" || status=$?
  cat tmp/desktop-smoke-session.log
  exit "$status"
fi

"$2" > tmp/desktop-smoke.log 2>&1 &
desktop=$!
trap 'kill "$desktop" 2>/dev/null || true; wait "$desktop" 2>/dev/null || true' EXIT
for second in {1..15}; do
  sleep 1
  kill -0 "$desktop"
done
xwininfo -root -tree | rg -F '"Viscosity Code"'
xwd -root -silent -out tmp/shots/desktop-smoke.xwd
if rg -in 'panicked|panic:' tmp/desktop-smoke.log; then exit 1; fi
echo "Desktop stayed alive for 15 seconds with no panic."
