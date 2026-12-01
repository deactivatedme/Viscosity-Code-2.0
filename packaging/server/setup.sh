#!/usr/bin/env bash
# Manual setup and health check of the Viscosity Code remote service (viscosityd) on an
# Ubuntu server with a systemd user session. Run it on the server, as the account that will
# own the remote service, never through sudo. See docs/REMOTE_SETUP.md.
#
#   setup.sh install [VISCOSITYD]   install or upgrade the binary and the user unit, enable
#                                   the unit and start it when no daemon is running.
#                                   VISCOSITYD defaults to the file next to this script,
#                                   then to the version already installed.
#   setup.sh check                  validate configuration and health: one line per check,
#                                   exit status 1 when a check fails.
#
# Nothing is asked and nothing outside the home directory is changed. The script is safe to
# run again: it installs the same files and does not restart a running daemon.
set -euo pipefail

unit_name=viscosityd.service
root=$HOME/.viscosity-code
bin=$root/bin
data=$root/daemon
link=$bin/viscosityd
unit_dir=$HOME/.config/systemd/user
unit=$unit_dir/$unit_name
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
user=$(id -un)

usage() { sed -n '2,14s/^# \{0,1\}//p' -- "${BASH_SOURCE[0]}"; }
die() {
  printf 'setup.sh: %s\n' "$*" >&2
  exit 1
}

# The version a viscosityd binary reports ("viscosityd 2.0.0"); fails when it does not run.
version_of() {
  local out pattern='^viscosityd ([A-Za-z0-9.+-]+)$'
  out=$("$1" --version 2>/dev/null) || return 1
  [[ $out =~ $pattern ]] || return 1
  printf '%s' "${BASH_REMATCH[1]}"
}

# One value of the record the running daemon keeps in daemon.json; empty when absent.
recorded() {
  sed -n "s/.*\"$1\":\"\{0,1\}\([^,\"}]*\).*/\1/p" -- "$data/daemon.json" 2>/dev/null || true
}

# The pid of the daemon holding the data directory; fails when none is running. The pid in
# daemon.json is believed only when that process holds the daemon's lock on daemon.lock
# (read from the kernel's lock table): a daemon that was killed leaves its record behind,
# and its pid may belong to an unrelated process by now.
running_pid() {
  local pid inode
  pid=$(recorded pid)
  [[ $pid =~ ^[0-9]+$ ]] || return 1
  kill -0 "$pid" 2>/dev/null || return 1
  inode=$(stat -c '%i' -- "$data/daemon.lock" 2>/dev/null) || return 1
  awk -v pid="$pid" -v inode="$inode" '
    $2 == "FLOCK" && $5 == pid { n = split($6, file, ":"); if (file[n] == inode) held = 1 }
    END { exit !held }' /proc/locks 2>/dev/null || return 1
  printf '%s' "$pid"
}

user_session() { systemctl --user show-environment >/dev/null 2>&1; }
main_pid() { systemctl --user show --property MainPID --value "$unit_name" 2>/dev/null || true; }
lingering() { loginctl show-user "$user" --property=Linger --value 2>/dev/null || true; }

install_service() {
  local binary=${1:-} version target pid
  if [[ -z $binary ]]; then
    if [[ -x $here/viscosityd ]]; then
      binary=$here/viscosityd
    elif [[ -x $link ]]; then
      binary=$link
    else
      die "no viscosityd binary: pass its path, or put it next to this script"
    fi
  fi
  [[ -f $binary && -x $binary ]] || die "$binary is not an executable file"
  version=$(version_of "$binary") ||
    die "$binary --version did not run or reported no version. Is it a viscosityd built for this machine ($(uname -sm))?"
  [[ -f $here/$unit_name ]] || die "$unit_name must be next to this script"
  command -v systemctl >/dev/null 2>&1 ||
    die "systemctl was not found: this script sets up a systemd user unit"
  user_session ||
    die "systemctl --user cannot reach a user session for $user. Log in as $user over SSH (not through su or sudo -u) and run this again."
  if [[ $(id -u) -eq 0 ]]; then
    echo "Warning: running as root. The remote service and every agent it starts will run as root; a dedicated unprivileged account is safer."
  fi

  (umask 077 && mkdir -p -- "$bin" "$data")
  chmod 700 -- "$root" "$bin" "$data"
  target=$bin/viscosityd-$version
  if ! cmp -s -- "$binary" "$target"; then
    install -m 755 -- "$binary" "$target.new"
    mv -f -- "$target.new" "$target"
  fi
  printf '%s' "$version" >"$bin/version"
  ln -sfn -- "viscosityd-$version" "$link"
  echo "Installed $target (version $version); $link links to it."

  # A unit runs with systemd's PATH. The daemon appends the directories recorded here, so
  # it finds the agent CLIs this shell finds.
  (umask 077 && printf '%s' "$PATH" >"$data/daemon.path.new")
  mv -f -- "$data/daemon.path.new" "$data/daemon.path"

  mkdir -p -- "$unit_dir"
  install -m 644 -- "$here/$unit_name" "$unit"
  systemctl --user daemon-reload
  systemctl --user enable "$unit_name"
  echo "Installed and enabled $unit."

  if pid=$(running_pid); then
    if [[ $(main_pid) == "$pid" ]]; then
      echo "$unit_name is already running (PID $pid) and was not restarted. To run a newly installed version, which ends the agent turns and terminals it is running:"
      echo "    systemctl --user restart $unit_name"
    else
      echo "A viscosityd that $unit_name did not start is running (PID $pid) and holds $data. The unit takes over once that one is stopped (from the app with Stop Remote Service, or with: kill $pid), then:"
      echo "    systemctl --user start $unit_name"
    fi
  else
    systemctl --user start "$unit_name"
    echo "Started $unit_name."
  fi

  if [[ $(lingering) != yes ]]; then
    cat <<EOF

Lingering is off for $user: systemd stops $unit_name when the last session of $user on this
server ends, and does not start it after a reboot. To keep the remote service running, run
this once (it needs an administrator; this script does not run it):

    sudo loginctl enable-linger $user

EOF
  fi
  echo "Validate with: ${BASH_SOURCE[0]} check"
}

failed=0
ok() { printf 'ok    %s: %s\n' "$1" "$2"; }
skip() { printf 'skip  %s: %s\n' "$1" "$2"; }
fail() {
  printf 'FAIL  %s: %s\n' "$1" "$2"
  failed=1
}

# "MODE OWNER" of a path, empty when it does not exist.
mode_owner() { stat -c '%a %U' -- "$1" 2>/dev/null || true; }

# The local address (as /proc prints it) of every TCP socket process $1 listens on.
listeners() {
  local fd target pattern='^socket:\[([0-9]+)\]$'
  for fd in "/proc/$1/fd"/*; do
    target=$(readlink -- "$fd" 2>/dev/null) || continue
    [[ $target =~ $pattern ]] || continue
    awk -v inode="${BASH_REMATCH[1]}" '$4 == "0A" && $10 == inode { print $2 }' \
      /proc/net/tcp /proc/net/tcp6 2>/dev/null || true
  done
}

# host.hello on the daemon's loopback port $1, authenticated with the token file. Prints
# "hostVersion protocolVersion instanceId". The token is read by the client, never printed.
hello() {
  python3 - "$1" "$data/daemon.token" <<'PY'
import base64, json, os, socket, struct, sys

port, token = int(sys.argv[1]), open(sys.argv[2]).read().strip()
sock = socket.create_connection(("127.0.0.1", port), timeout=5)
key = base64.b64encode(os.urandom(16)).decode()
sock.sendall(
    f"GET /rpc HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
    f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode()
)
stream = sock.makefile("rb")
if b" 101 " not in stream.readline():
    sys.exit("the port did not accept a WebSocket connection")
while stream.readline() not in (b"\r\n", b""):
    pass


def send(message):
    data, mask = json.dumps(message).encode(), os.urandom(4)
    size = bytes([0x80 | len(data)]) if len(data) < 126 else b"\xfe" + struct.pack(">H", len(data))
    sock.sendall(b"\x81" + size + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))


def receive():
    while True:
        head = stream.read(2)
        if len(head) < 2:
            sys.exit("the daemon closed the connection")
        size = head[1] & 0x7F
        if size == 126:
            size = struct.unpack(">H", stream.read(2))[0]
        elif size == 127:
            size = struct.unpack(">Q", stream.read(8))[0]
        data = stream.read(size)
        if head[0] & 0x0F == 8:
            code = struct.unpack(">H", data[:2])[0] if len(data) >= 2 else 0
            sys.exit("the daemon rejected the token in daemon.token" if code == 4401 else f"closed with code {code}")
        if head[0] & 0x0F == 1:
            return json.loads(data)


send({"type": "auth", "token": token})
if receive().get("type") != "ready":
    sys.exit("the daemon did not accept the connection")
send({"id": 1, "method": "host.hello", "params": {}})
reply = receive()
while reply.get("id") != 1:
    reply = receive()
if not reply.get("ok"):
    sys.exit("host.hello returned an error")
result = reply["result"]
print(result.get("hostVersion"), result.get("protocolVersion"), result.get("instanceId"))
PY
}

check() {
  local version stamp found start pid port session=0 address answer listening loopback
  if [[ -x $link ]] && version=$(version_of "$link"); then
    stamp=$(cat -- "$bin/version" 2>/dev/null || true)
    if [[ $stamp == "$version" ]]; then
      ok binary "$link runs, version $version"
    else
      fail binary "$link is version $version but $bin/version says '$stamp'; run setup.sh install again"
    fi
  else
    fail binary "$link is missing or its --version does not run; run setup.sh install"
  fi

  for found in "$root" "$data"; do
    if [[ $(mode_owner "$found") == "700 $user" ]]; then
      ok directory "$found is private to $user (mode 700)"
    else
      fail directory "$found should be a directory with mode 700 owned by $user, found '$(mode_owner "$found")'; fix with: chmod 700 $found"
    fi
  done

  start=$(sed -n 's/^ExecStart=//p' -- "$unit" 2>/dev/null || true)
  if [[ -z $start ]]; then
    fail unit "$unit is missing or has no ExecStart; run setup.sh install"
  elif [[ $start != "%h/.viscosity-code/bin/viscosityd "* || $start != *"--data-dir %h/.viscosity-code/daemon"* || $start == *--token-stdin* ]]; then
    fail unit "$unit does not start ~/.viscosity-code/bin/viscosityd on ~/.viscosity-code/daemon the way the app expects; run setup.sh install"
  else
    ok unit "$unit starts ~/.viscosity-code/bin/viscosityd on ~/.viscosity-code/daemon"
  fi

  if command -v systemctl >/dev/null 2>&1 && user_session; then
    session=1
    ok session "systemctl --user reaches the user session of $user"
  else
    fail session "systemctl --user cannot reach a user session for $user; log in as $user over SSH, not through su or sudo -u"
  fi
  if ((session)); then
    found=$(systemctl --user is-enabled "$unit_name" 2>/dev/null || true)
    if [[ $found == enabled ]]; then
      ok enabled "$unit_name is enabled"
    else
      fail enabled "$unit_name is '${found:-unknown}'; fix with: systemctl --user enable $unit_name"
    fi
    found=$(systemctl --user is-active "$unit_name" 2>/dev/null || true)
    if [[ $found == active ]]; then
      ok active "$unit_name is active"
    else
      fail active "$unit_name is '${found:-unknown}'; see: systemctl --user status $unit_name"
    fi
  else
    skip enabled "no user session"
    skip active "no user session"
  fi

  if [[ $(lingering) == yes ]]; then
    ok linger "lingering is on for $user: the service survives logout and starts at boot"
  else
    fail linger "lingering is off for $user: the service stops with the last session and does not start at boot; fix with: sudo loginctl enable-linger $user"
  fi

  port=$(recorded port)
  if ! pid=$(running_pid); then
    if [[ -e $data/daemon.json ]]; then
      fail daemon "$data/daemon.json is a stale record: PID '$(recorded pid)' is not a daemon holding $data; see $data/daemon.log"
    else
      fail daemon "no running daemon is recorded in $data/daemon.json; see $data/daemon.log"
    fi
    skip token "no running daemon"
    skip listener "no running daemon"
    skip hello "no running daemon"
  else
    if [[ $(mode_owner "$data/daemon.json") != "600 $user" ]]; then
      fail daemon "$data/daemon.json should have mode 600 owned by $user, found '$(mode_owner "$data/daemon.json")'"
    elif ((session)) && [[ $(main_pid) != "$pid" ]]; then
      fail daemon "the daemon holding $data (PID $pid) was not started by $unit_name; stop it, then: systemctl --user start $unit_name"
    else
      ok daemon "running, PID $pid, port $port, recorded in $data/daemon.json"
    fi

    if [[ -f $data/daemon.token && $(mode_owner "$data/daemon.token") == "600 $user" ]]; then
      ok token "$data/daemon.token is readable by $user only (mode 600)"
    else
      fail token "$data/daemon.token should be a file with mode 600 owned by $user, found '$(mode_owner "$data/daemon.token")'; fix with: chmod 600 $data/daemon.token"
    fi

    listening=0
    loopback=1
    while read -r address; do
      [[ -n $address ]] || continue
      case ${address%:*} in
      0100007F | 00000000000000000000000001000000) ;;
      *) loopback=0 ;;
      esac
      if [[ $((16#${address##*:})) == "$port" ]]; then listening=1; fi
    done < <(listeners "$pid")
    if ! ((loopback)); then
      fail listener "PID $pid listens on an address that is not loopback"
    elif ! ((listening)); then
      fail listener "PID $pid does not listen on the recorded port $port"
    else
      ok listener "PID $pid listens on 127.0.0.1:$port and on no other interface"
    fi

    if ! command -v python3 >/dev/null 2>&1; then
      skip hello "python3 is not installed, so there is no client to ask the daemon"
    elif answer=$(hello "$port" 2>&1); then
      if [[ ${answer##* } == "$(recorded instanceId)" ]]; then
        ok hello "host.hello answered: version ${answer%% *}, the instance recorded in daemon.json"
      else
        fail hello "host.hello was answered by another instance than daemon.json records"
      fi
    else
      fail hello "host.hello through 127.0.0.1:$port failed: ${answer##*$'\n'}"
    fi
  fi
  return "$failed"
}

case ${1:-install} in
install)
  shift || true
  install_service "$@"
  ;;
check) check ;;
-h | --help | help) usage ;;
*)
  usage >&2
  exit 2
  ;;
esac
