# Remote server setup

How to prepare an Ubuntu server for Viscosity Code, install the remote service on it, validate
it, and operate it. Everything here describes what the code does; where something was not
exercised against a real machine, [the implementation checklist](IMPLEMENTATION_CHECKLIST.md)
says so. The design is in [ARCHITECTURE §12.2](ARCHITECTURE.md), the security model in
[SECURITY](SECURITY.md).

`<server>` and `<user>` below stand for your server's address and the account on it. Nothing in
the app or in the scripts contains a host, a user, a password or a key.

## What runs where

The desktop app connects to the server over SSH with its own SSH client (it does not use the
`ssh` program). On the server it runs **`viscosityd`**, the same backend the desktop runs locally,
as the SSH user. The app calls it "the helper" where it installs it and "the remote service"
where it runs.

- `viscosityd` listens on `127.0.0.1` on a port the system picks, never on another interface.
- It writes `~/.viscosity-code/daemon/daemon.json` (port, process id, protocol version, instance
  id) and `~/.viscosity-code/daemon/daemon.token`, both readable by the owner only (mode `0600`).
  The token is random and new on every start of the service.
- The app reads both files over SFTP inside the SSH connection, opens an SSH channel to that
  loopback port, authenticates with the token, and reports the workspace open only after
  `host.hello` answers with the recorded instance id. The token never travels outside SSH, and
  another account on the server that connects to the port is refused without it.
- Each server profile chooses how long the service lives ("Remote service" in the profile):
  **Persistent** (the default for new profiles) keeps it, its agent turns and its terminals
  running after you disconnect; **Session** runs it only while the app is connected.

## Requirements

Server:

- Ubuntu 22.04 or newer on x86_64 for the bundled helper (it is built on Ubuntu 22.04).
- OpenSSH server with SFTP, and local TCP forwarding to the server's own loopback permitted for
  the account (`AllowTcpForwarding yes` or `local`). Without it the app reports "The server
  refuses port forwarding" and starts nothing.
- For supervision by systemd: a systemd user session for the account (present when you log in
  over SSH on a stock Ubuntu) and lingering enabled for it (see [After a reboot](#after-a-reboot-linger)).
  Without these the service still runs, as a detached process.
- `python3` only for the last line of `setup.sh check` (it is the client that asks the service
  `host.hello`); the check is skipped without it.
- The agent CLIs you want to use, installed for that account. The server view's "Server tools"
  section shows which were found and where.

Desktop: Viscosity Code on macOS, Windows or Linux. Installers built by the release workflow
carry the Linux x86_64 helper on all three. A build without it says so in the server view and
cannot install the helper; use [Install by hand](#install-by-hand) then. This guide,
`setup.sh` and `viscosityd.service` are built into the app: **Show Manual Server Setup** in the
server view's "Remote workspace" section (also a command in the palette) shows all three, each
with a Copy button.

## A restricted service account

The remote service and every agent, terminal and build it starts run as the SSH user, with
that user's permissions. Use a dedicated account that is not an administrator, rather than
your own login. On the server, as an administrator:

```sh
sudo adduser --disabled-password --gecos "" <user>     # no password: key login only
sudo loginctl enable-linger <user>                     # see "After a reboot"
```

Do not add the account to `sudo` or any other administrative group. Install your public key
for it (see the next section for creating one):

```sh
sudo install -d -m 700 -o <user> -g <user> /home/<user>/.ssh
sudo install -m 600 -o <user> -g <user> /dev/null /home/<user>/.ssh/authorized_keys
echo 'ssh-ed25519 AAAA... you@desktop' | sudo tee -a /home/<user>/.ssh/authorized_keys
```

Restrict what the account may do over SSH by adding this to `/etc/ssh/sshd_config` (or a file
in `/etc/ssh/sshd_config.d/`), then `sudo systemctl reload ssh`:

```
Match User <user>
    PasswordAuthentication no
    KbdInteractiveAuthentication no
    AllowTcpForwarding local
    PermitOpen 127.0.0.1:*
    AllowAgentForwarding no
    X11Forwarding no
```

`PermitOpen 127.0.0.1:*` is what the app needs: it reaches the service only through the
server's own loopback. With this rule, forwards you add in the app to any other destination are
refused and shown as "The server refuses port forwarding".

What this account's remote service can and cannot reach:

- It can read and write what the account can: its home directory, the project directories you
  give it, and anything on the server that is readable by every user. Keep projects for this
  account in directories it owns.
- It can run any program the account can run and make outbound network connections; agent CLIs
  need both.
- It cannot become another user. The account has no `sudo` rights, and the systemd unit sets
  `NoNewPrivileges`, so setuid programs such as `sudo` do not work in remote terminals either.
- It accepts connections on loopback only, and only with the token.
- Under the systemd unit its memory and its number of tasks are capped (defaults `MemoryHigh=70%`,
  `MemoryMax=80%`, `TasksMax=4096`). Change them with `systemctl --user edit viscosityd.service`;
  the installers replace the unit file but leave such drop-ins alone. The ceilings cover the
  service and everything it starts together. Above `MemoryHigh` the kernel slows the group
  down and reclaims memory. At `MemoryMax` the kernel kills one process of the group, the one
  it picks (usually the largest: a build, an agent CLI, a language server). The unit sets
  `OOMPolicy=continue`, so only that process ends: its agent turn or terminal fails, and the
  service, the other turns and the other terminals keep running. If the process killed is the
  service itself, systemd ends what it left running and starts the service again
  (`Restart=on-failure`); the turns that were running show as interrupted.

The app does not create accounts, change `sshd_config` or run `sudo`.

## Connecting from your desktop

Create a key if you have none, give the server its public half, and check that login works.
The app verifies the server's host key itself: on the first connection it shows the fingerprint
and connects only after you accept it; a changed key is refused.

**macOS** (Terminal):

```sh
ssh-keygen -t ed25519
ssh-copy-id -i ~/.ssh/id_ed25519.pub <user>@<server>
ssh <user>@<server> 'echo ok'
```

**Ubuntu**:

```sh
ssh-keygen -t ed25519
ssh-copy-id -i ~/.ssh/id_ed25519.pub <user>@<server>
ssh <user>@<server> 'echo ok'
```

**Windows** (PowerShell, built-in OpenSSH):

```powershell
ssh-keygen -t ed25519
Get-Content $env:USERPROFILE\.ssh\id_ed25519.pub | ssh <user>@<server> "mkdir -p ~/.ssh && chmod 700 ~/.ssh && cat >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys"
ssh <user>@<server> "echo ok"
```

For an account without a password, an administrator installs the key as shown in the previous
section instead of `ssh-copy-id`.

Then, in Viscosity Code, open **Remote Servers**, add a server (host, port, user name) and pick
the authentication:

- **Private key**: the path of the key file (`~/.ssh/id_ed25519`, on Windows
  `C:\Users\<you>\.ssh\id_ed25519`). A passphrase is asked for when the key needs one and is not
  stored, so, as with a password, a connection made with a passphrase is not reconnected
  automatically; load the key into an SSH agent to keep automatic reconnection.
- **SSH agent**: the keys loaded in your agent. On macOS and Ubuntu that is the agent named by
  `SSH_AUTH_SOCK` (`ssh-add ~/.ssh/id_ed25519`). On Windows it is the built-in OpenSSH agent
  service:

  ```powershell
  Get-Service ssh-agent | Set-Service -StartupType Automatic
  Start-Service ssh-agent
  ssh-add $env:USERPROFILE\.ssh\id_ed25519
  ```

- **Password**: see below.

### Password-based SSH

A profile can authenticate with the account's password when the server allows it
(`PasswordAuthentication yes` for that account). The app asks for the password each time it
connects and passes it to that one connection attempt. It is not saved: not in the profile, not
in the database, not in a log, and the UI drops it once it is submitted. Two consequences:

- Automatic reconnection does not apply to a password profile (nor to one whose jump host uses a
  password). When the connection drops the
  profile shows as disconnected and you connect, and type the password, again. A persistent
  remote service keeps running meanwhile.
- A wrong password is reported as "SSH authentication failed" with what the server offered and
  what was tried.

Password login is most useful for the first connection, to install a key; after that switch the
profile to the key and turn password authentication off for the account.

## Install with the app

1. Connect to the server in **Remote Servers**.
2. In "Remote workspace", choose **Install Helper…** and confirm. The app uploads `viscosityd`
   to `~/.viscosity-code/bin/viscosityd-<version>` over SFTP, checks its size and, where the
   server has `sha256sum`, its SHA-256 before putting it in place, and makes
   `~/.viscosity-code/bin/viscosityd` a link to it.
3. For a Persistent profile the app then decides how the service is supervised and tells you
   which it is:
   - **systemd user unit**: when `systemctl --user` reaches a user session and lingering is
     enabled for the account, it writes `~/.config/systemd/user/viscosityd.service`
     (from [`packaging/server/viscosityd.service`](../packaging/server/viscosityd.service)),
     runs `systemctl --user daemon-reload` and `systemctl --user enable viscosityd.service`.
     Nothing is started yet.
   - **detached process**: otherwise, and it says exactly why: `systemctl` was not found,
     `systemctl --user` cannot reach a user session, lingering is off (with the
     `loginctl enable-linger <user>` command to run), or enabling the unit failed. Fix the
     cause and install again to get the unit.
   A unit that is already on the server (from `setup.sh`, or from before lingering was turned
   off) is not lost: without lingering the app leaves it as it is and does not start it, and when
   replacing or enabling it fails it is put back as it was and the app says that it still starts
   the service. While such a unit stays enabled, systemd itself still starts it at the account's
   next login and restarts it after a crash (`Restart=on-failure`); run
   `systemctl --user disable viscosityd.service` on the server if you do not want that.
4. **Open Remote Workspace** starts the service if it is not running: with
   `systemctl --user start viscosityd.service` when the unit exists **and** lingering is on,
   otherwise as a detached process in its own session, which is not stopped when you
   disconnect. It then attaches to it.

A service that the unit is already running without lingering (systemd started it when the
account logged in, or `setup.sh install` did) is not replaced, because that would end the
work it runs. The server view then warns, above **Open Remote Workspace**, that the service,
its agent turns and its terminals will not keep running after you disconnect, with the
`loginctl enable-linger <user>` command (which needs an administrator). Without administrator
rights: **Stop Remote Service**, then **Open Remote Workspace**, which starts the service detached
from systemd, and run `systemctl --user disable viscosityd.service` so that systemd does not start
it again at the next login. Once lingering is on the warning is gone.

A Session profile gets no unit: its service is started for each connection and ends with it.

## Install by hand

Use this when the desktop build carries no helper, or when you prefer to set the server up
yourself. You need three files: the `viscosityd` program for the server and
[`setup.sh`](../packaging/server/setup.sh) and
[`viscosityd.service`](../packaging/server/viscosityd.service) from `packaging/server`. The
release workflow publishes them together, with the program's SHA-256, as the artifact
`viscosityd-linux-x64`. From a source checkout on Linux x86_64, build the program with
`cargo build --release -p viscosityd` (it is `target/release/viscosityd`).

The program's version must be the desktop app's version: the app looks for
`~/.viscosity-code/bin/viscosityd-<its own version>` and treats any other version as not
installed.

Copy the files to the server (the same command on macOS, Ubuntu and Windows PowerShell):

```sh
ssh <user>@<server> "mkdir -p viscosity-setup"
scp viscosityd setup.sh viscosityd.service <user>@<server>:viscosity-setup/
```

Then on the server, logged in over SSH as the account that will run the service (not through
`su` or `sudo -u`, which give no user session):

```sh
cd ~/viscosity-setup
sha256sum -c viscosityd.sha256      # if you copied the hash file too
chmod +x viscosityd
bash setup.sh install ./viscosityd
```

`setup.sh install` asks nothing, changes nothing outside the home directory and never runs
`sudo`. It:

1. checks that the program runs (`--version`) and that `systemctl --user` reaches a user
   session, and stops before changing anything if either fails;
2. installs the program as `~/.viscosity-code/bin/viscosityd-<version>`, writes the version
   stamp the app reads, and links `~/.viscosity-code/bin/viscosityd` to it; the directories are
   private to the account (mode `0700`);
3. records the shell's `PATH` in `~/.viscosity-code/daemon/daemon.path`, so the service, which
   systemd starts with its own short `PATH`, finds the agent CLIs your shell finds;
4. installs the unit, runs `systemctl --user daemon-reload` and
   `systemctl --user enable viscosityd.service`, and starts it unless a service is already
   running (a running one is never restarted by the script). A service counts as running
   only when the process recorded in `daemon.json` holds the lock on `daemon.lock`; a stale
   record is ignored and the unit is started;
5. if lingering is off, explains what that means and prints the command for an administrator:
   `sudo loginctl enable-linger <user>`.

Running it again is safe: it installs the same files and leaves a running service alone.

## Validate: `setup.sh check`

```sh
bash setup.sh check
```

prints one line per check, starting with `ok`, `FAIL` or `skip`, and exits with status 1 when
any check failed. A `FAIL` line says what was found and how to fix it.

| Check | Passes when |
| --- | --- |
| `binary` | `~/.viscosity-code/bin/viscosityd` runs and its version matches the version stamp |
| `directory` (two lines) | `~/.viscosity-code` and `~/.viscosity-code/daemon` have mode `0700` and belong to the account |
| `unit` | the installed unit starts `~/.viscosity-code/bin/viscosityd` on `~/.viscosity-code/daemon`, without `--token-stdin` |
| `session` | `systemctl --user` reaches the account's user session |
| `enabled`, `active` | the unit is enabled and active |
| `linger` | lingering is on for the account |
| `daemon` | `daemon.json` names the process that holds the service's lock on `daemon.lock` (read from `/proc/locks`), is mode `0600`, and that process is the unit's main process. A record left by a killed service, whose process id may belong to something else by now, is reported as stale |
| `token` | `daemon.token` is a file with mode `0600` owned by the account |
| `listener` | every TCP socket the service listens on is on loopback, and one is the recorded port (read from `/proc`) |
| `hello` | `host.hello` through the loopback port, authenticated with the token file, is answered by the instance `daemon.json` records (needs `python3`) |

The check is for the systemd setup. A service the app started as a detached process fails at
least `unit`, `enabled`, `active` and `daemon`.

In the app, the server view shows the same service from the other side: whether it runs, its
process id, instance, version and what supervises it, and the measured round trip of
`host.hello` once a remote workspace is open.

## Operating the service

### Stop

- In the app: **Stop Remote Service…** in the server view. It ends the agent turns and
  terminals the service runs; those turns are shown as interrupted. Sessions and files stay.
- On the server, under systemd: `systemctl --user stop viscosityd.service`.
- On the server, detached: `kill <pid>` with the process id that `bash setup.sh check` prints
  on its `daemon` line. That one is confirmed to hold the service's lock; the number in
  `~/.viscosity-code/daemon/daemon.json` alone may be left over from a service that was
  killed and belong to another process by now.

The service starts again the next time a remote workspace is opened, or at the next boot when
the unit is enabled.

### Upgrade

After the desktop app is updated, opening a remote workspace on a server whose service is still
the old version reports "Remote daemon was started by another version" and leaves it running.
Then:

- With the app: **Install Helper…** (uploads the new version and moves the link), **Stop
  Remote Service…**, **Open Remote Workspace**.
- By hand: copy the new `viscosityd`, run `bash setup.sh install ./viscosityd`, then
  `systemctl --user restart viscosityd.service` (this ends the work the service is running).

Old `viscosityd-<version>` files stay in `~/.viscosity-code/bin` until you delete them or
uninstall.

### Uninstall

- In the app: **Uninstall Helper…**. It stops the service, disables and removes the user unit
  if one is installed, and removes `~/.viscosity-code/bin` and `~/.viscosity-code/daemon`
  (the remote service's database, settings and log). Project files are not touched.
- By hand:

  ```sh
  systemctl --user disable --now viscosityd.service
  rm ~/.config/systemd/user/viscosityd.service
  systemctl --user daemon-reload
  rm -rf ~/.viscosity-code/bin ~/.viscosity-code/daemon
  ```

### After a reboot (linger)

systemd runs an account's user units only while the account has a session, unless lingering is
enabled for it. Without lingering the unit is stopped when the account's last session on the
server ends and is not started at boot; this is why the app installs and starts the unit only
when lingering is on, warns about a unit-run service without it, and why `setup.sh install`
prints the command and `setup.sh check` fails on it. An administrator enables it once:

```sh
sudo loginctl enable-linger <user>
loginctl show-user <user> --property=Linger     # Linger=yes
```

With lingering and the enabled unit, the service starts at boot and is restarted after a
failure (`Restart=on-failure`). Work that was running when the server went down is not
resumed: after the app reconnects, those agent turns show as interrupted ("The host stopped
while this turn was running.") and the app tells you the remote service restarted. Sessions,
their history and files are kept.

Without the unit, nothing starts the service after a reboot until you open a remote workspace
again; the result is the same from then on.

### Logs

- `~/.viscosity-code/daemon/daemon.log`: the service's own log. Owner-only, secrets redacted,
  rotated at 1 MiB with the previous file kept as `daemon.log.1`. The server view shows its end
  under "Remote service log".
- `~/.viscosity-code/daemon/daemon.start.log`: what a detached start printed before the service
  opened its log, including why it could not start.
- Under systemd: `systemctl --user status viscosityd.service` and
  `journalctl --user -u viscosityd.service` for starts, stops and exit statuses.
- "Connection log" in the server view: the app's SSH connection events for that server.

## Diagnostics and fixes

The app names the cause of a failure, with its detail and a suggested fix, in the server view
and in the error toast. The ones that concern setup:

| Shown as | Meaning | Fix |
| --- | --- | --- |
| SSH authentication failed | The server rejected the key, agent or password. The detail lists what the server offered and what was tried. | Check the user name and the profile's authentication; install the public key in `~/.ssh/authorized_keys`. |
| Private key passphrase required | The key file is encrypted. | Enter the passphrase when asked. |
| SSH agent unavailable | No agent answered, or it holds no key. | Start the agent and add the key (`ssh-add`; on Windows start the `ssh-agent` service). |
| SSH authentication expired | A reconnect was rejected with credentials that worked before. | Restore the key in `authorized_keys` or renew the certificate, then reconnect. |
| Unknown SSH host key / SSH host key changed | First contact, or the server's key is not the one accepted earlier. | Compare the fingerprint with the server's (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the server). A changed key is refused. |
| Could not resolve the server, SSH operation timed out, SSH server is unreachable | Host unreachable. | Check the address, DNS and the network route. |
| SSH connection refused | Nothing accepts SSH on that port. | Check the port and that `sshd` runs. |
| The server refuses port forwarding | `sshd` forbids the forwarded connection to the server's loopback. The service is not started. | Allow it for the account: `AllowTcpForwarding local` and `PermitOpen 127.0.0.1:*`. A service that is already running there can still be seen, stopped and uninstalled from the app. |
| Nothing accepts connections at the forwarded destination | A forward you added points at a closed port. | Check the destination and that the program listens. |
| Remote helper is not installed | No `viscosityd-<app version>` on the server. | Install Helper…, or install by hand. |
| Remote helper did not start | The service did not record a port. The detail carries the start log of a detached start, or what `systemctl --user status viscosityd.service` says when the unit was started. | Read the detail and `daemon.start.log`, or `journalctl --user -u viscosityd.service`; run `~/.viscosity-code/bin/viscosityd --version` on the server. |
| Remote daemon was started by another version | The running service is not the app's version. | See [Upgrade](#upgrade). |
| Remote daemon did not answer | A process has the recorded id but could not be confirmed to be the service. It is left untouched. | Try again; if it stays so, end that process on the server. |
| Remote service pairing is invalid | The service on the recorded port rejects the stored token or is another instance. | End that service on the server, then open the remote workspace again. |
| Agent CLI is not installed on the server | A supported CLI was not found on the searched path. | Install it for the account; "Directories searched" in Server tools lists where the app looked. |
| Agent CLI is signed out | The CLI reports no login. | Sign in from a remote terminal on the server. |
| Remote directory is not usable | The directory does not exist or is not a directory. | Enter a directory that exists on the server. |
| Insufficient permissions on the server | The account cannot read or write the path. | Fix the owner or mode, or choose a directory the account owns. |

## What was verified, and how

The tests run against a private OpenSSH server on the test machine and against stand-in
`systemctl` and `loginctl` scripts; no real `systemd --user` session, no reboot and no second
machine were available. The unit file is read by systemd's own parser in a test
(`systemd-analyze verify --user`, which rejects unknown or malformed directives), but what its
directives do at run time (the memory ceiling and `OOMPolicy=continue`, `KillMode`, restarts),
lingering and the boot start are taken from systemd's documented behaviour, not observed. The release workflow that bundles the
helper into the macOS and Windows installers has not been run. See the 1d rows of
[the implementation checklist](IMPLEMENTATION_CHECKLIST.md) for each item's status and tests.
