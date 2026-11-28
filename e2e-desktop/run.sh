#!/usr/bin/env bash
set -euo pipefail

command -v tauri-driver >/dev/null
command -v WebKitWebDriver >/dev/null
mkdir -p tmp/shots
source scripts/desktop-cleanup.sh
profile=$(mktemp -d "$PWD/tmp/m4a-desktop.XXXXXX")
desktop_profile=$profile
install_desktop_cleanup
mkdir -m 700 "$profile/home"
export XDG_DATA_HOME="$profile/data" XDG_CONFIG_HOME="$profile/config" XDG_CACHE_HOME="$profile/cache" XDG_RUNTIME_DIR="$profile"
export HOME="$profile/home" SHELL=/bin/sh PS1='desk $ '
GDK_BACKEND=x11 setsid xvfb-run -a -s '-screen 0 1280x800x24' dbus-run-session -- \
  node e2e-desktop/desktop.mjs "$profile" &
display=$!
desktop_groups+=("$display")
wait "$display"
