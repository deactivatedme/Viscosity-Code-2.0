import { createElement } from "react";
import { create } from "zustand";
import { confirm } from "../../design/primitives/Dialog";
import type { HostConnection } from "../../host/connection";
import type { DevinCreate } from "../../protocol/generated/DevinCreate";
import type { DevinInfo } from "../../protocol/generated/DevinInfo";
import type { DevinMessage } from "../../protocol/generated/DevinMessage";
import type { DevinSession } from "../../protocol/generated/DevinSession";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import { showError } from "../../shell/toasts";
import { sameSession, sessionTitle } from "./model";
import styles from "./devin.module.css";

type Ref = Pick<DevinSession, "accountId" | "sessionId">;
type State = {
  ui?: DevinUI;
  info?: DevinInfo;
  /** Devin API accounts of this host. */
  accounts: ProviderAccount[];
  accountId?: string;
  /** Sessions this host polls, across accounts: what the unified session list shows. */
  tracked: DevinSession[];
  /** The selected account's sessions as the vendor lists them, a page at a time. */
  sessions: DevinSession[];
  cursor: string | null;
  loading: boolean;
  listError?: string;
  detail?: DevinSession;
  messages: DevinMessage[];
  messageCursor: string | null;
  detailError?: string;
};
const initial: State = {
  accounts: [],
  tracked: [],
  sessions: [],
  cursor: null,
  loading: false,
  messages: [],
  messageCursor: null,
};
export const devinStore = create<State>(() => initial);
const message = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

/** Devin cloud sessions of one host. The work runs in Devin's cloud; this only asks about it. */
export class DevinUI {
  private alive = true;
  private stops: (() => void)[];
  private listed = 0;
  private opened = 0;
  /** The detail's `updatedAt` when its timeline was last read. */
  private timelineAt: string | null | undefined;
  /** Where the last page read starts in `messages`, and the cursor it was read after. */
  private tail: { start: number; after?: string } = { start: 0 };
  constructor(readonly host: HostConnection) {
    devinStore.setState({ ...initial, ui: this });
    this.stops = [
      host.on("devin.sessionChanged", ({ session }) => this.changed(session)),
      host.on("accounts.changed", () => void this.reload().catch(showError)),
      host.on("host.eventsLost", () => void this.reload().catch(showError)),
    ];
    void host
      .call("devin.info", {})
      .then((info) => this.alive && devinStore.setState({ info }))
      .catch(showError);
    void this.reload().catch(showError);
  }
  /** Accounts and tracked sessions; the vendor's list is read when the view asks. */
  async reload() {
    const [{ accounts }, { sessions }] = await Promise.all([
      this.host.call("accounts.list", {}),
      this.host.call("devin.tracked", {}),
    ]);
    if (!this.alive) return;
    const devin = accounts.filter(({ provider }) => provider === "devin");
    const current = devinStore.getState().accountId;
    devinStore.setState({
      accounts: devin,
      tracked: sessions,
      accountId: devin.some(({ id }) => id === current)
        ? current
        : devin[0]?.id,
    });
  }
  private changed(session: DevinSession) {
    devinStore.setState((state) => ({
      tracked: session.id
        ? [
            session,
            ...state.tracked.filter((item) => !sameSession(item, session)),
          ]
        : state.tracked.filter((item) => !sameSession(item, session)),
      sessions: state.sessions.map((item) =>
        sameSession(item, session) ? session : item,
      ),
      // A notice that did not follow a read carries no structured output: keep what was read.
      detail:
        state.detail && sameSession(state.detail, session)
          ? {
              ...session,
              structuredOutput:
                session.structuredOutput ?? state.detail.structuredOutput,
            }
          : state.detail,
    }));
    const { detail } = devinStore.getState();
    // The vendor has no message stream: read the rest of the timeline when the session moved.
    if (
      detail &&
      sameSession(detail, session) &&
      session.updatedAt !== this.timelineAt
    ) {
      this.timelineAt = session.updatedAt;
      void this.messages("update").catch((error: unknown) =>
        devinStore.setState({ detailError: message(error) }),
      );
    }
  }
  selectAccount(accountId: string) {
    devinStore.setState({ accountId, sessions: [], cursor: null });
    return this.list();
  }
  /** Reads the vendor's list from the start, or the next page after the vendor's cursor. */
  async list(more = false) {
    const { accountId, cursor, sessions } = devinStore.getState();
    if (!accountId) return;
    const request = ++this.listed;
    devinStore.setState({ loading: true, listError: undefined });
    try {
      const page = await this.host.call("devin.listSessions", {
        accountId,
        after: more && cursor ? cursor : undefined,
      });
      if (!this.alive || request !== this.listed) return;
      devinStore.setState({
        sessions: more ? [...sessions, ...page.items] : page.items,
        cursor: page.hasNextPage ? page.endCursor : null,
      });
    } catch (error) {
      if (this.alive && request === this.listed)
        devinStore.setState({ listError: message(error) });
    } finally {
      if (this.alive && request === this.listed)
        devinStore.setState({ loading: false });
    }
  }
  /** Opens a session's detail: its current state and its messages, read from the vendor. */
  async open(ref: Ref) {
    const request = ++this.opened;
    this.forgetTimeline();
    const known = [
      ...devinStore.getState().tracked,
      ...devinStore.getState().sessions,
    ].find((item) => sameSession(item, ref));
    devinStore.setState({
      accountId: ref.accountId,
      detail: known,
      messages: [],
      messageCursor: null,
      detailError: undefined,
    });
    try {
      const detail = await this.host.call("devin.getSession", {
        accountId: ref.accountId,
        sessionId: ref.sessionId,
      });
      if (!this.alive || request !== this.opened) return;
      devinStore.setState({ detail });
      this.timelineAt = detail.updatedAt;
      await this.messages();
    } catch (error) {
      if (this.alive && request === this.opened)
        devinStore.setState({ detailError: message(error) });
    }
  }
  close() {
    this.opened++;
    this.forgetTimeline();
    devinStore.setState({
      detail: undefined,
      messages: [],
      messageCursor: null,
    });
  }
  /** The cursor and read time belong to the open session; another session starts from nothing. */
  private forgetTimeline() {
    this.tail = { start: 0 };
    this.timelineAt = undefined;
  }
  /**
   * Reads the timeline in pages of 100, at most ten at a time: from the start, `more` after
   * the vendor's cursor, or `update` from the last page read, which is read again because a
   * last page has no cursor to continue from.
   */
  async messages(mode: "start" | "more" | "update" = "start") {
    const { detail, messageCursor, messages } = devinStore.getState();
    if (!detail) return;
    // New messages come after the pages not read yet: "Load more" reaches them.
    if (mode === "update" && messageCursor) return;
    const request = this.opened;
    const update = mode === "update";
    let after =
      mode === "more"
        ? (messageCursor ?? undefined)
        : update
          ? this.tail.after
          : undefined;
    const items =
      mode === "more"
        ? [...messages]
        : update
          ? messages.slice(0, this.tail.start)
          : [];
    let tail = { start: items.length, after };
    for (let page = 0; page < 10; page++) {
      tail = { start: items.length, after };
      const result = await this.host.call("devin.messages", {
        accountId: detail.accountId,
        sessionId: detail.sessionId,
        first: 100,
        after,
      });
      items.push(...result.items);
      after = result.hasNextPage ? (result.endCursor ?? undefined) : undefined;
      if (!after) break;
    }
    if (this.alive && request === this.opened) {
      this.tail = tail;
      devinStore.setState({ messages: items, messageCursor: after ?? null });
    }
  }
  async refresh() {
    const { detail } = devinStore.getState();
    await Promise.all([
      this.list(),
      this.reload(),
      detail && this.open(detail),
    ]);
  }
  /** Starts a session. The account named in the confirmation is the one that is charged. */
  async create(request: Omit<DevinCreate, "confirm">) {
    const account = devinStore
      .getState()
      .accounts.find(({ id }) => id === request.accountId);
    if (!account) return false;
    if (
      (await confirm({
        title: "Start a Devin session?",
        body: [
          `This spends the Devin allowance of the account "${account.alias}". This prompt is sent to Devin exactly as shown:`,
          createElement(
            "pre",
            {
              key: "prompt",
              className: styles.pre,
              "aria-label": "Prompt to send",
            },
            request.prompt,
          ),
        ],
        actions: [
          { id: "start", label: "Start Session", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      })) !== "start"
    )
      return false;
    const session = await this.host.call("devin.createSession", {
      ...request,
      confirm: true,
    });
    void this.list();
    await this.open(session);
    return true;
  }
  async send(text: string) {
    const { detail } = devinStore.getState();
    if (!detail || !text.trim()) return;
    const session = await this.host.call("devin.sendMessage", {
      accountId: detail.accountId,
      sessionId: detail.sessionId,
      message: text,
    });
    this.seen(session);
    // A change notice with this `updatedAt` reads nothing more.
    this.timelineAt = session.updatedAt;
    await this.messages("update");
  }
  async terminate() {
    const { detail } = devinStore.getState();
    if (!detail) return;
    if (
      (await confirm({
        title: `Terminate ${sessionTitle(detail)}?`,
        body: "Devin stops working on this session. This cannot be undone from this app.",
        actions: [
          { id: "terminate", label: "Terminate Session", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      })) !== "terminate"
    )
      return;
    this.seen(
      await this.host.call("devin.terminate", {
        accountId: detail.accountId,
        sessionId: detail.sessionId,
        confirm: true,
      }),
    );
  }
  /** Pinning makes this host poll a session it did not create; unpinning stops that. */
  async pin(ref: Ref, pinned: boolean) {
    const params = { accountId: ref.accountId, sessionId: ref.sessionId };
    if (pinned) this.seen(await this.host.call("devin.track", params));
    else {
      await this.host.call("devin.untrack", params);
      devinStore.setState((state) => ({
        sessions: state.sessions.map((item) =>
          sameSession(item, ref) ? { ...item, id: null } : item,
        ),
        detail:
          state.detail && sameSession(state.detail, ref)
            ? { ...state.detail, id: null }
            : state.detail,
      }));
    }
  }
  /** An answer of the vendor for a session that may not be tracked (no change notice then). */
  private seen(session: DevinSession) {
    if (!this.alive) return;
    devinStore.setState((state) => ({
      sessions: state.sessions.map((item) =>
        sameSession(item, session) ? session : item,
      ),
      detail:
        state.detail && sameSession(state.detail, session)
          ? session
          : state.detail,
    }));
  }
  dispose() {
    this.alive = false;
    for (const stop of this.stops) stop();
    devinStore.setState(initial);
  }
}
