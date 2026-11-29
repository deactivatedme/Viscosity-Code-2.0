#!/usr/bin/env bash
set -euo pipefail
base=(build-essential pkg-config libwebkit2gtk-4.1-dev libxdo-dev libssl-dev
  libdbus-1-dev libayatana-appindicator3-dev librsvg2-dev)
case "${1:-}" in
  test) extra=(openssh-server openssh-client python3) ;;
  ui) extra=(webkit2gtk-driver xvfb xauth dbus-daemon x11-utils x11-apps imagemagick openbox) ;;
  *) echo "Usage: $0 test|ui" >&2; exit 2 ;;
esac
if [[ "${2:-}" == --print ]]; then
  printf '%s\n' "${base[@]}" "${extra[@]}"
  exit
fi
apt-get -o APT::Update::Error-Mode=any update
apt-get install -y "${base[@]}" "${extra[@]}"
if [[ "$1" == test ]]; then
  install -d -m 0755 /run/sshd
fi
