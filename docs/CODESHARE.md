# Codeshare — design

Status: **implemented; verified on Linux.** The guest policy, files hidden from guests and
result filtering (§2), the encrypted transport, invites, join/accept, resumption, and the relay
(§2, §5), co-editing and presence (§3), shared-session proposals, funded `metered_direct` sends,
shared terminals, and chat (§4), and the user interface are implemented and covered by Rust and
two-browser Playwright tests. Windows, macOS, and a relay on a separate machine are unverified.

Codeshare lets two to four people work in the same project at the same time. One person hosts: the
project, the files, the terminals, and the agents all live on the host's machine. Guests join from
their own Viscosity Code and see and edit the host's workspace live.

## 1. Model

- **Everything runs on the host.** A guest's app is a second user interface onto the host's `Host`
  (the same RPC protocol the desktop shell and `viscosityd` use), restricted by a guest policy.
  Nothing is copied to the guest except what they open.
- **The guest side is a local proxy.** The guest's own `Host` opens the encrypted channel to the
  host and exposes it to the guest UI as a loopback WebSocket with a one-time token, exactly like
  attaching to a remote helper. The UI switches its active host to it and shows a persistent
  "Codeshare with <host>" indicator; leaving returns to the local workspace.
- **No cloud service.** Two transports:
  1. *Direct*: the host listens on a chosen address and port (loopback by default; LAN or a
     forwarded port only when the host picks it explicitly).
  2. *Relay*: both sides connect outbound to a small relay (`viscosity-relay`) that anyone can run
     on their own server. The relay forwards opaque frames between a room's members and stores
     nothing.

## 2. Security

- **End-to-end encryption.** Every guest connection runs a Noise handshake
  (`Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`, crate `snow`) keyed by a 32-byte secret carried in the
  invite. All RPC traffic is inside that channel. A relay, or anyone on the path, sees ciphertext,
  a room identifier, and message sizes and timing.
- **Invites.** `vcs1:<payload>:<check>`: transport endpoints, room id, the pre-shared secret, the
  host's display name, an expiry (default 30 minutes to join). An invite admits **one** guest and
  is void after use, on expiry, or when revoked. The code is a secret: the UI says so and never
  logs it.
- **Host approval.** Knowing the invite is not enough. After the handshake the host sees
  "<name> wants to join" with the guest's key fingerprint and must accept. The host can remove a
  guest at any time, which closes the channel immediately.
- **Default deny.** Every RPC method is classified in `crates/vc-protocol/guest-policy.json`
  (enforced by a test that no method is unclassified): `denied`, `allowed`, or
  `allowed_with:<permission>`, plus argument constraints. The dispatcher evaluates the policy for
  the calling principal before any handler runs; the owner principal is unchanged.
- **Scope.** A guest can only touch the one shared workspace root. Path checks use the existing
  `PathPolicy`, restricted to that root for guest principals. Events are filtered the same way:
  a guest receives file, collaboration, presence, shared-terminal, and shared-session events for
  that workspace and nothing else.
- **Never available to guests, regardless of permissions:** settings, accounts and secrets, the
  credential store, usage and routing data, servers and tunnels, extensions, backgrounds, other
  workspaces, checkpoints restore, privacy deletion, the share administration methods, answering
  agent tool-permission prompts, and anything that reveals the host's data directory or
  environment.
- **Audit.** Every guest request that changes something (write, rename, delete, terminal input,
  proposal) is appended to a per-session audit log the host can read.

### Permissions the host grants per session

| Permission | Default | Gives the guest |
| --- | --- | --- |
| `edit` | on | Co-editing; create, rename, move, delete (to the host's trash) inside the workspace |
| `propose` | on | Writing prompts into shared agent sessions as proposals (see §4) |
| `terminal` | **off** | Input to terminals the host marks as shared. The UI warns that this is command execution on the host's computer |
| `git` | off | Stage, unstage, commit in the shared repository |
| `metered_direct` | off | Sending prompts directly on metered API-key accounts, within a session budget (see §4) |

## 3. Working together

- **Co-editing.** Open text documents are backed by a CRDT (Yjs). The host's `Host` keeps the
  document state (`yrs`) and relays updates; each UI binds its Monaco model to the shared document.
  Saving writes the shared text to disk on the host through the normal atomic, conflict-checked
  path, preserving the file's encoding. Outside a share, the editor behaves exactly as before.
- **Presence.** Participants (name, colour) in the title bar; cursors and selections in the
  editor; which file each person has open in the explorer.
- **Shared sessions and terminals.** The host chooses which agent sessions and terminals are
  shared. Guests see them live.
- **Chat.** A plain text side channel between participants.

## 4. Agents and whose account pays

Agents always run on the host's machine, under the host's own sign-in, started by the host's app.
A guest never receives a credential, a token, or direct access to a provider.

- **Subscription-backed agents** (Claude Code, Codex, Cursor, Devin, Antigravity, any agent the
  host signed in to with a personal plan): a guest with `propose` can write a prompt into a shared
  session. It appears to the host as a proposal ("<guest> proposes: …") and is sent only when the
  host presses **Send** (or edits it first, or dismisses it). There is no setting that sends guest
  prompts on these agents without the host's action. Reason: letting another person drive a
  personal subscription unattended is account sharing under those providers' terms and puts the
  host's account at risk. With per-prompt approval the host remains the operator of their own
  account, as in pair programming.
- **Metered API-key accounts**: usage is billed to the key's owner per request, and the host may
  choose to fund a collaborator. With `metered_direct` the guest can send directly on API accounts
  the host selects, up to a per-session budget enforced by the existing spending check; the host
  sees each request in the audit log and can revoke at any time.
- Tool-permission prompts from any agent are always answered by the host.

## 5. Relay

`viscosity-relay` is a single binary: WebSocket rooms keyed by room id, frames forwarded between
the host and each guest, size and rate limits, idle timeouts, no persistence, no accounts. It can
terminate TLS itself (certificate files) or sit behind a reverse proxy. Because traffic is
end-to-end encrypted, a relay operator cannot read or alter it; TLS is still recommended to hide
metadata. Running a relay opens a public port on that server and is the operator's decision.

## Running a relay

`viscosity-relay` is built with the workspace (`cargo build --release -p viscosity-relay`); Linux
release builds publish it with an example systemd unit (`packaging/relay/viscosity-relay.service`).

```sh
viscosity-relay --listen 0.0.0.0:8787 \
  --tls-cert /etc/viscosity-relay/fullchain.pem --tls-key /etc/viscosity-relay/privkey.pem
```

| Option | Default | Meaning |
| --- | --- | --- |
| `--listen` | `127.0.0.1:8787` | Address and port. Use a public address only on a server you intend to expose. |
| `--tls-cert`, `--tls-key` | none | PEM files; with both, the relay serves `wss://`. Without them, terminate TLS in a reverse proxy or use `ws://` on a trusted network. |
| `--max-rooms` | 256 | Open rooms (one per running share). |
| `--max-frame` | 1 MiB + 4 bytes | Largest frame accepted; larger frames close the sender's connection. |
| `--idle-timeout` | 600 s | Rooms without traffic are closed. Peers send a ping every 20 s, so only dead rooms idle. |
| `--max-connections-per-ip` | 16 | Simultaneous connections from one address. |

A room is one host and up to four guest connections. On start the relay prints
`{"type":"listening","url":…}`. It logs room open and close counts and byte totals only: no room
ids, addresses, or frame contents. It keeps nothing on disk. `SIGINT`/`SIGTERM` stop accepting,
close every room, and exit within five seconds. Hosts give the relay URL when starting a share
(`share.start` with `relayUrl`); a host whose relay connection drops re-registers its room every five seconds,
and guests reconnect within the five-minute resumption window.

## 6. Not in the first version

Voice or video, following another person's viewport, more than four participants, guests bringing
their own agents into the host's workspace, offline merge of diverged documents, and sharing over
the public internet without either a relay or a port the host forwards.
