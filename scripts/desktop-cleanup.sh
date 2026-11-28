#!/usr/bin/env bash
# Shared by the Xvfb launchers. Each launcher owns its process groups and profile.
desktop_groups=()
desktop_profile=

remove_desktop_profile() {
  local profile=$1 mount
  for mount in "$profile/doc" "$profile/runtime/doc"; do
    if findmnt -rn --mountpoint "$mount" >/dev/null 2>&1; then
      fusermount3 -u -z "$mount" >/dev/null 2>&1 || true
    fi
  done
  rm -rf --one-file-system -- "$profile"
}

desktop_cleanup() {
  local pid
  for pid in "${desktop_groups[@]}"; do kill -TERM -- "-$pid" 2>/dev/null || true; done
  for pid in "${desktop_groups[@]}"; do wait "$pid" 2>/dev/null || true; done
  if [[ -n $desktop_profile ]]; then remove_desktop_profile "$desktop_profile"; fi
}

install_desktop_cleanup() {
  trap desktop_cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 129' HUP
}
