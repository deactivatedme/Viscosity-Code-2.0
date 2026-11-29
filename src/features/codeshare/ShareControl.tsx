// The owner's share control in the title bar: "Share" while idle; while sharing a live
// dot, and a popover to invite, admit, set permissions, fund API accounts, read the
// audit log, and stop.
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { Popover, ScrollArea } from "../../design/primitives/Popover";
import { Button, TextInput } from "../../design/primitives/controls";
import {
  SegmentedControl,
  Switch,
} from "../../design/primitives/settingsControls";
import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import { showError, showToast } from "../../shell/toasts";
import { getSetting } from "../settings/settingsStore";
import { workspaceStore } from "../workspace/workspaceStore";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import type { SharePermissions } from "../../protocol/generated/SharePermissions";
import type { ShareMode } from "../../protocol/generated/ShareMode";
import { registerCommand } from "../../shell/commands";
import { codeshareStore } from "./store";
import { ParticipantList } from "./TitleStatus";
import { PERMISSIONS, terminalWarning } from "./permissions";
import { defaultPermissions } from "./CodeshareSettings";
import styles from "./codeshare.module.css";

const LOOPBACK = new Set(["127.0.0.1", "::1", "localhost"]);

function time(iso: string) {
  return new Date(iso).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
}

function StartForm({ close }: { close(): void }) {
  const workspace = workspaceStore((state) => state.workspace);
  const [mode, setMode] = useState<ShareMode>(() =>
    getSetting("share.relayUrl") ? "relay" : "direct",
  );
  const [relayUrl, setRelayUrl] = useState(() => getSetting("share.relayUrl"));
  const [address, setAddress] = useState("127.0.0.1");
  const [port, setPort] = useState("0");
  const [name, setName] = useState(() => getSetting("share.displayName"));
  const [permissions, setPermissions] = useState<SharePermissions>(() =>
    defaultPermissions(getSetting("share.defaultPermissions")),
  );
  const [hidden, setHidden] = useState(() =>
    getSetting("share.hiddenFromGuests").join("\n"),
  );
  const [shareNew, setShareNew] = useState(false);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const exposed = mode === "direct" && !LOOPBACK.has(address.trim());

  const start = async () => {
    const controller = codeshareStore.getState().controller;
    if (!controller || !workspace) return;
    setBusy(true);
    setError(undefined);
    try {
      if (permissions.terminal && !(await terminalWarning("guests"))) return;
      const portNumber = Number.parseInt(port, 10);
      await controller.start({
        workspaceId: workspace.id,
        mode,
        displayName: name.trim(),
        permissions,
        shareNewSessions: shareNew,
        hiddenFromGuests: hidden
          .split("\n")
          .map((line) => line.trim())
          .filter(Boolean),
        ...(mode === "relay"
          ? { relayUrl: relayUrl.trim() }
          : {
              address: address.trim(),
              port: Number.isFinite(portNumber) ? portNumber : 0,
              allowNonLoopback: exposed,
            }),
      });
    } catch (failure) {
      setError(HostError.from(failure).message);
    } finally {
      setBusy(false);
    }
  };

  if (!workspace)
    return <p className={styles.note}>Open a folder to share it.</p>;
  return (
    <form
      className={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        void start();
      }}
    >
      <h2 className={styles.heading}>Share {workspace.name}</h2>
      <p className={styles.note}>
        Guests work in this folder on your computer. You admit each person and
        can remove them at any time.
      </p>
      <label className={styles.field}>
        <span>Your name</span>
        <TextInput
          value={name}
          maxLength={40}
          onChange={(e) => setName(e.target.value)}
          required
        />
      </label>
      <SegmentedControl<ShareMode>
        label="Connection"
        value={mode}
        onChange={setMode}
        choices={[
          { value: "relay", label: "Relay" },
          { value: "direct", label: "Direct" },
        ]}
      />
      {mode === "relay" ? (
        <label className={styles.field}>
          <span>Relay URL</span>
          <TextInput
            value={relayUrl}
            placeholder="wss://relay.example.org"
            onChange={(e) => setRelayUrl(e.target.value)}
            required
          />
          <small>
            The relay forwards encrypted traffic. It sees when you connect, not
            what you share.
          </small>
        </label>
      ) : (
        <div className={styles.row2}>
          <label className={styles.field}>
            <span>Address</span>
            <TextInput
              value={address}
              onChange={(e) => setAddress(e.target.value)}
            />
          </label>
          <label className={styles.field}>
            <span>Port</span>
            <TextInput
              value={port}
              inputMode="numeric"
              onChange={(e) => setPort(e.target.value.replace(/\D/g, ""))}
            />
          </label>
        </div>
      )}
      {exposed && (
        <p className={styles.warning} role="alert">
          {address.trim()} is not this computer only. Anyone who can reach it
          can try to join with an invite; traffic stays encrypted.
        </p>
      )}
      <fieldset className={styles.permissions}>
        <legend>Guests may</legend>
        {PERMISSIONS.map(({ key, label, description }) => (
          <div key={key} className={styles.permissionRow}>
            <span>
              <strong>{label}</strong>
              <small>{description}</small>
            </span>
            <Switch
              label={label}
              checked={permissions[key]}
              onChange={(value) =>
                setPermissions({ ...permissions, [key]: value })
              }
            />
          </div>
        ))}
        <div className={styles.permissionRow}>
          <span>
            <strong>Share new agent sessions</strong>
            <small>
              Sessions you create while sharing are shared automatically.
            </small>
          </span>
          <Switch
            label="Share new agent sessions"
            checked={shareNew}
            onChange={setShareNew}
          />
        </div>
      </fieldset>
      <label className={styles.field}>
        <span>Hidden from guests (one pattern per line)</span>
        <textarea
          className={styles.textarea}
          value={hidden}
          rows={5}
          spellCheck={false}
          onChange={(e) => setHidden(e.target.value)}
        />
        <small>Fixed while sharing. .git is always hidden.</small>
      </label>
      {error && (
        <p className={styles.warning} role="alert">
          {error}
        </p>
      )}
      <div className={styles.actions}>
        <Button onClick={close}>Cancel</Button>
        <Button variant="primary" type="submit" disabled={busy || !name.trim()}>
          Start Sharing
        </Button>
      </div>
    </form>
  );
}

function Invite() {
  const invite = codeshareStore((state) => state.invite);
  const pending = codeshareStore(
    useShallow((state) => state.share?.pendingInvites ?? []),
  );
  const create = async () => {
    const controller = codeshareStore.getState().controller;
    await controller?.createInvite();
  };
  return (
    <section className={styles.section} aria-label="Invite">
      <h3>Invite</h3>
      {invite ? (
        <div className={styles.invite}>
          <code data-invite-code="">{invite.code}</code>
          <div className={styles.actions}>
            <Button
              size="sm"
              onClick={() =>
                void navigator.clipboard
                  .writeText(invite.code)
                  .then(() => showToast("Invite copied"))
                  .catch(showError)
              }
            >
              Copy
            </Button>
            <Button
              size="sm"
              onClick={() => codeshareStore.setState({ invite: null })}
            >
              Done
            </Button>
          </div>
          <small>
            Admits one person. Expires at {time(invite.expiresAt)}. Anyone with
            this code can ask to join until then; you still accept each person.
            It is shown only once.
          </small>
        </div>
      ) : (
        <>
          <Button size="sm" onClick={() => void create().catch(showError)}>
            Create Invite
          </Button>
          {pending.length > 0 && (
            <small>
              {pending.length} unused invite{pending.length === 1 ? "" : "s"},
              the last expiring at {time(pending[pending.length - 1].expiresAt)}
              .
            </small>
          )}
        </>
      )}
    </section>
  );
}

function JoinRequests() {
  const requests = codeshareStore((state) => state.joinRequests);
  if (!requests.length) return null;
  return (
    <section className={styles.section} aria-label="Join requests">
      <h3>Wants to join</h3>
      {requests.map((request) => (
        <div
          key={request.requestId}
          className={styles.request}
          data-join-request={request.name}
        >
          <span>
            <strong>{request.name}</strong>
            <small>
              Fingerprint <code>{request.fingerprint}</code>. Check it matches
              what {request.name} sees.
            </small>
          </span>
          <div className={styles.actions}>
            <Button
              size="sm"
              onClick={() =>
                void codeshareStore
                  .getState()
                  .controller?.reject(request.requestId)
                  .catch(showError)
              }
            >
              Reject
            </Button>
            <Button
              size="sm"
              variant="primary"
              onClick={() =>
                void codeshareStore
                  .getState()
                  .controller?.accept(request.requestId)
                  .catch(showError)
              }
            >
              Accept
            </Button>
          </div>
        </div>
      ))}
    </section>
  );
}

function FundedAccounts() {
  const share = codeshareStore((state) => state.share);
  const host = codeshareStore((state) => state.controller?.host);
  const [accounts, setAccounts] = useState<ProviderAccount[]>([]);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!host) return;
    void host
      .call("accounts.list", {})
      .then(({ accounts }) =>
        setAccounts(accounts.filter((item) => item.metered && item.enabled)),
      )
      .catch(() => setAccounts([]));
  }, [host]);
  if (!share || !host || !accounts.length) return null;
  const funded = new Map(
    share.fundedAccounts.map((item) => [item.accountId, item]),
  );
  const save = async (accountId: string, budget: number | null) => {
    const next = share.fundedAccounts
      .filter((item) => item.accountId !== accountId)
      .map(({ accountId: id, budgetUsd }) => ({ accountId: id, budgetUsd }));
    if (budget !== null) next.push({ accountId, budgetUsd: budget });
    await host.call("share.update", { fundedAccounts: next });
  };
  return (
    <section className={styles.section} aria-label="Funded API accounts">
      <h3>Funded API accounts</h3>
      <small>
        Guests with Funded API can send prompts directly on these metered
        accounts, up to the budget. You pay for that usage.
      </small>
      {accounts.map((account) => {
        const state = funded.get(account.id);
        const draft =
          drafts[account.id] ?? (state ? String(state.budgetUsd) : "");
        return (
          <div key={account.id} className={styles.request}>
            <span>
              <strong>{account.alias}</strong>
              <small>
                {state
                  ? `$${state.spentUsd.toFixed(2)} of $${state.budgetUsd.toFixed(2)} used`
                  : "Not funded"}
              </small>
            </span>
            <div className={styles.actions}>
              <TextInput
                aria-label={`Budget for ${account.alias} in US dollars`}
                className={styles.budget}
                value={draft}
                inputMode="decimal"
                placeholder="$"
                onChange={(e) =>
                  setDrafts({ ...drafts, [account.id]: e.target.value })
                }
              />
              <Button
                size="sm"
                onClick={() => {
                  const value = Number.parseFloat(draft);
                  void save(
                    account.id,
                    Number.isFinite(value) && value > 0 ? value : null,
                  ).catch(showError);
                }}
              >
                {draft.trim() ? "Set" : "Remove"}
              </Button>
            </div>
          </div>
        );
      })}
    </section>
  );
}

function Audit() {
  const audit = codeshareStore((state) => state.audit);
  return (
    <details className={styles.section}>
      <summary>Audit log ({audit.length})</summary>
      <ScrollArea className={styles.audit}>
        {audit.length === 0 ? (
          <small>
            Nothing yet. Changes and refused requests by guests appear here.
          </small>
        ) : (
          <ul>
            {[...audit].reverse().map((entry, index) => (
              <li key={`${entry.at}:${index}`}>
                <time>{time(entry.at)}</time> {entry.guestName} · {entry.method}
                {entry.target ? ` · ${entry.target}` : ""} · {entry.outcome}
              </li>
            ))}
          </ul>
        )}
      </ScrollArea>
    </details>
  );
}

function Sharing({ close }: { close(): void }) {
  const share = codeshareStore((state) => state.share);
  if (!share) return null;
  const stop = async () => {
    const action = await confirm({
      title: "Stop sharing?",
      body: "Every guest is disconnected at once. Unsaved shared edits stay in your editor.",
      actions: [
        { id: "stop", label: "Stop Sharing", variant: "primary" },
        { id: "cancel", label: "Cancel" },
      ],
      cancelId: "cancel",
    });
    if (action !== "stop") return;
    await codeshareStore.getState().controller?.stop();
    close();
  };
  const relay = share.endpoints.find((item) => item.kind === "relay");
  const direct = share.endpoints.find((item) => item.kind === "direct");
  return (
    <div className={styles.form}>
      <h2 className={styles.heading}>
        <span className={styles.live} aria-hidden="true" /> Sharing
      </h2>
      <p className={styles.note}>
        {share.state === "relay_lost"
          ? "The relay connection dropped. Reconnecting…"
          : relay
            ? `Through ${relay.url ?? "a relay"}`
            : direct
              ? `Direct on ${direct.host ?? "Unavailable"}:${direct.port ?? "Unavailable"}`
              : "Unavailable"}
      </p>
      <JoinRequests />
      <Invite />
      <section className={styles.section} aria-label="Participants">
        <h3>Participants</h3>
        <ParticipantList onJump={close} />
      </section>
      <FundedAccounts />
      <Audit />
      <div className={styles.actions}>
        <Button onClick={() => void stop().catch(showError)}>
          Stop Sharing
        </Button>
      </div>
    </div>
  );
}

export function ShareControl() {
  const share = codeshareStore((state) => state.share);
  const requests = codeshareStore((state) => state.joinRequests.length);
  const proposals = codeshareStore(
    (state) =>
      state.proposals.filter((item) => item.status === "pending").length,
  );
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLButtonElement>(null);
  useEffect(
    () =>
      registerCommand({
        id: "share.open",
        title: "Codeshare: Share This Folder…",
        category: "Codeshare",
        run: () => setOpen(true),
      }),
    [],
  );
  useEffect(() => {
    if (requests > 0) setOpen(true);
  }, [requests]);
  const badge = requests + proposals;
  return (
    <>
      <button
        ref={anchor}
        type="button"
        className={styles.shareButton}
        aria-expanded={open}
        aria-label={share ? "Sharing: manage Codeshare" : "Share this folder"}
        onClick={() => setOpen((value) => !value)}
      >
        {share && <span className={styles.live} aria-hidden="true" />}
        {share ? "Sharing" : "Share"}
        {badge > 0 && <span className={styles.badge}>{badge}</span>}
      </button>
      <Popover
        open={open}
        anchor={anchor.current}
        placement="bottom-end"
        onClose={() => setOpen(false)}
        label="Codeshare"
        className={styles.popover}
      >
        <ScrollArea className={styles.scroll}>
          {share ? (
            <Sharing close={() => setOpen(false)} />
          ) : (
            <StartForm close={() => setOpen(false)} />
          )}
        </ScrollArea>
      </Popover>
    </>
  );
}
