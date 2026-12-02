import { activeEnvironment } from "../environments/settings";
import { defaultAdapter } from "./defaultAdapter";
import { isCliIntegration, resolveAdapterId, visibleAdapters } from "./catalog";
import type { RoutingPolicy } from "../../protocol/generated/RoutingPolicy";
import type { TaskKind } from "../../protocol/generated/TaskKind";
import { usd } from "../stack/usageModel";
import { create } from "zustand";
import { pick } from "../../design/primitives/QuickPick";
import { confirmMetered, meteredRequest } from "../stack/metered";
import { stackStore } from "../stack/StackUI";
import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { AgentEventEntry } from "../../protocol/generated/AgentEventEntry";
import type { AgentEventEnvelope } from "../../protocol/generated/AgentEventEnvelope";
import type { AgentSessionOptions } from "../../protocol/generated/AgentSessionOptions";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { AgentUpdateParams } from "../../protocol/generated/AgentUpdateParams";
import type { ContextItem } from "../../protocol/generated/ContextItem";
import type { Decision } from "../../protocol/generated/Decision";
import type { ExportFormat } from "../../protocol/generated/ExportFormat";
import { showError } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import { builtinPersonas } from "../personas/personas";
import { getSetting, setSetting } from "../settings/settingsStore";
import type { TerminalSession } from "../terminal/TerminalSession";
import { objectState, updateWorkspaceState } from "../workspace/workspaceState";
import { codeshareStore, isCodeshareGuest } from "../codeshare/store";
import { wrapPersona } from "./conversation";
import { lastSeq, mergeEvents } from "./eventLog";
import { offerRows } from "./handoffOffer";
import type { HandoffEdits } from "../../protocol/generated/HandoffEdits";

type State = {
  adapters: AgentAdapterInfo[];
  policy?: RoutingPolicy;
  sessions: AgentSession[];
  selected?: AgentSession;
  events: AgentEventEnvelope[];
  focusSeq?: number;
  preparedDraft?: { text: string };
  sessionOptions?: AgentSessionOptions;
  probing: boolean;
  fetching: boolean;
  /** This view is reading the events it missed (after a reconnect or lost events). */
  recovering: boolean;
  /** The conversation is scrolled to its latest output. */
  following: boolean;
  error?: string;
  query: string;
};

/**
 * Events of the displayed session kept in memory while the user follows the latest output;
 * the oldest are dropped as new ones arrive and are paged back in from the host on scroll.
 * While the user reads further back, up to twice as many are kept and the newest are
 * dropped instead; they load again when the user returns to the latest output.
 */
export const EVENT_WINDOW = 5000;
const empty: State = {
  adapters: [],
  policy: undefined,
  preparedDraft: undefined,
  sessions: [],
  events: [],
  focusSeq: undefined,
  probing: false,
  fetching: false,
  recovering: false,
  following: true,
  query: "",
  selected: undefined,
  sessionOptions: undefined,
  error: undefined,
};
export const agentStore = create<State>(() => empty);
/**
 * The persisted events of the session each workspace last showed. A view that opens the
 * same session again (after a reconnect, or on returning to a workspace) starts from
 * them and asks only for what came after the last one.
 */
const kept = new Map<
  string,
  { sessionId: string; events: AgentEventEnvelope[] }
>();

export class AgentUI {
  private alive = true;
  private stops: (() => void)[];
  private selection = 0;
  private listed = 0;
  private probed = 0;
  /** The latest adapter probe, settled or not. */
  private pending: Promise<unknown> = Promise.resolve();
  private displayed: string | undefined;
  private creating?: Promise<void>;
  private syncing = 0;
  /** Deltas that arrived after events were lost and before the gap was refetched. */
  private late = new WeakSet<AgentEventEnvelope>();
  /** The newest events were dropped while the user read back: the view is not caught up. */
  private behind = false;
  /** A timeline jump is paging back: scroll reports from the conversation wait for it. */
  private jumping = false;
  constructor(
    public host: HostConnection,
    public editor: EditorSession,
    private terminal: () => TerminalSession | undefined,
  ) {
    agentStore.setState(empty);
    this.stops = [
      // A Codeshare guest's session list follows the sessions the host shares.
      codeshareStore.subscribe((state, previous) => {
        if (
          state.sharedSessions !== previous.sharedSessions &&
          state.role === "guest"
        )
          void this.list(agentStore.getState().query).catch(showError);
      }),
      host.on("extensions.changed", () => void this.refresh().catch(showError)),
      host.on("accounts.changed", () => {
        void this.refresh().catch(showError);
      }),
      host.on("settings.changed", ({ scope, key }) => {
        if (
          scope === "user" &&
          ["agents.acp.custom", "agents.acp.overrides"].includes(key)
        )
          void this.refresh().catch(showError);
        if (
          key === "routing.policy" &&
          (scope === "user" || scope === `workspace:${editor.workspace.id}`)
        )
          void this.refreshPolicy().catch(showError);
      }),
      host.on("agents.event", (entry) => {
        if (!this.alive || entry.sessionId !== this.displayed) return;
        if (entry.seq === null && this.syncing) this.late.add(entry);
        agentStore.setState(({ events }) => ({
          // A persisted event that a fetch already delivered is not applied twice; while
          // the view is behind, the stream waits for the catch-up when the user returns.
          ...(this.behind ||
          (entry.seq !== null && entry.seq <= lastSeq(events))
            ? {}
            : { events: this.bound([...events, entry]) }),
          ...(entry.event.type === "sessionOptions"
            ? { sessionOptions: entry.event.options }
            : {}),
        }));
      }),
      // The transport dropped events: catch up from the cursors instead of trusting the view.
      host.on("host.eventsLost", () => void this.sync().catch(showError)),
      host.on("agents.sessionsCleared", ({ workspaceId }) => {
        if (!this.alive || (workspaceId && workspaceId !== editor.workspace.id))
          return;
        this.displayed = undefined;
        this.selection++;
        agentStore.setState({ selected: undefined, events: [] });
        updateWorkspaceState(host, editor.workspace, "agents", {});
        void this.list(agentStore.getState().query).catch(showError);
      }),
      host.on("agents.sessionChanged", ({ session }) => {
        if (!this.alive || session.workspaceId !== this.editor.workspace.id)
          return;
        agentStore.setState((state) => {
          // A change event carries no Git observation: the branch read last is kept.
          const known = [state.selected, ...state.sessions].find(
            (item) => item?.id === session.id && item.branch,
          );
          const next = {
            ...session,
            branch: session.branch ?? known?.branch,
            worktree: session.worktree ?? known?.worktree,
          };
          return {
            sessions: [
              ...(state.query ? [] : [next]),
              ...state.sessions.flatMap((item) =>
                item.id === session.id ? (state.query ? [next] : []) : [item],
              ),
            ],
            ...(session.id === this.displayed ? { selected: next } : {}),
          };
        });
      }),
    ];
    void this.refresh().catch(showError);
    void this.list("").catch(showError);
    void this.refreshPolicy().catch(showError);
    const selected = objectState(
      objectState(editor.workspace.state).agents,
    ).selected;
    const resume = kept.get(editor.workspace.id);
    kept.delete(editor.workspace.id);
    if (typeof selected === "string")
      void (
        resume?.sessionId === selected
          ? this.resume(selected, resume.events)
          : this.select(selected, false)
      ).catch((error: unknown) => {
        if (HostError.from(error).code !== "not_found") showError(error);
      });
  }

  dispose() {
    if (this.alive && this.displayed) {
      kept.set(this.editor.workspace.id, {
        sessionId: this.displayed,
        events: agentStore.getState().events.filter(({ seq }) => seq !== null),
      });
      // The local workspace and one remote one are all a window returns to.
      if (kept.size > 4) kept.delete(kept.keys().next().value ?? "");
    }
    this.alive = false;
    for (const stop of this.stops) stop();
  }

  refresh() {
    const run = this.probe();
    // What a new chat waits for; a failed probe leaves the list as it was.
    this.pending = run.catch(() => undefined);
    return run;
  }

  private async probe() {
    // Codeshare guests do not see the host's installed agents.
    if (isCodeshareGuest()) return;
    const request = ++this.probed;
    agentStore.setState({ probing: true });
    try {
      const { adapters } = await this.host.call("agents.adapters", {});
      if (this.alive && request === this.probed)
        agentStore.setState({ adapters });
    } finally {
      if (this.alive && request === this.probed)
        agentStore.setState({ probing: false });
    }
  }

  async list(query: string) {
    const request = ++this.listed;
    agentStore.setState({ query });
    const workspaceId = this.editor.workspace.id;
    const { sessions } = query
      ? await this.host.call("agents.searchSessions", { workspaceId, query })
      : await this.host.call("agents.listSessions", { workspaceId });
    if (this.alive && this.listed === request)
      agentStore.setState({ sessions });
  }

  async select(sessionId: string, open = true, limit = 700) {
    const request = ++this.selection;
    const old = agentStore.getState();
    if (sessionId !== this.displayed) {
      this.behind = false;
      agentStore.setState({
        selected: old.sessions.find((item) => item.id === sessionId),
        events: [],
        following: true,
        focusSeq: undefined,
        sessionOptions: undefined,
        error: undefined,
      });
    }
    this.displayed = sessionId;
    agentStore.setState({ fetching: true });
    try {
      const { session, events, options } = await this.host.call(
        "agents.getSession",
        {
          sessionId,
          limit,
        },
      );
      if (!this.alive || this.selection !== request) return;
      const seq = events.at(-1)?.seq ?? 0;
      agentStore.setState((state) => ({
        selected:
          (state.selected?.lastSeq ?? 0) > session.lastSeq
            ? state.selected
            : session,
        sessionOptions: state.events.some(
          (event) =>
            event.event.type === "sessionOptions" && (event.seq ?? 0) > seq,
        )
          ? state.sessionOptions
          : (options ?? undefined),
        events: this.merge(state.events, sessionId, events),
      }));
      updateWorkspaceState(this.host, this.editor.workspace, "agents", {
        selected: sessionId,
      });
      if (open) await setSetting("layout.agentPanelVisible", true);
    } finally {
      if (this.alive && this.selection === request)
        agentStore.setState({ fetching: false });
    }
  }

  private merge(
    shown: AgentEventEnvelope[],
    sessionId: string,
    page: AgentEventEntry[],
  ) {
    return this.bound(
      mergeEvents(
        shown,
        page.map((event) => ({ ...event, sessionId })),
        this.late,
      ),
    );
  }

  /** Applies the event window to the displayed session's events (see EVENT_WINDOW). */
  private bound(events: AgentEventEnvelope[]) {
    if (agentStore.getState().following)
      return events.length > EVENT_WINDOW
        ? events.slice(-EVENT_WINDOW)
        : events;
    if (events.length <= 2 * EVENT_WINDOW) return events;
    this.behind = true;
    return events.slice(0, 2 * EVENT_WINDOW);
  }

  /** The conversation reports whether it is scrolled to the latest output. */
  follow(following: boolean) {
    if (this.jumping || agentStore.getState().following === following) return;
    agentStore.setState({ following });
    if (following && this.behind) void this.catchUp().catch(showError);
  }

  /**
   * Back at the latest output after the newest events were dropped: loads the newest page
   * (the window keeps no more than that), then what arrived after it. The view stays behind
   * until the page is in, so a failed request is retried on the next return.
   */
  private async catchUp() {
    const sessionId = this.displayed;
    const request = this.selection;
    const current = () =>
      this.alive &&
      this.selection === request &&
      this.displayed === sessionId &&
      agentStore.getState().following;
    if (!sessionId) return;
    try {
      const { session, events, options } = await this.host.call(
        "agents.getSession",
        { sessionId, limit: EVENT_WINDOW },
      );
      if (!current()) return;
      this.behind = false;
      agentStore.setState((state) => ({
        selected: session,
        sessionOptions: options ?? state.sessionOptions,
        events: this.merge([], sessionId, events),
      }));
    } catch (error) {
      if (current()) agentStore.setState({ following: false });
      throw error;
    }
    await this.sync();
  }

  /** Loads the page before the oldest loaded event; false when there is none. */
  async earlier(limit = 1000) {
    const sessionId = this.displayed;
    const request = this.selection;
    const beforeSeq = agentStore
      .getState()
      .events.find(({ seq }) => seq !== null)?.seq;
    if (!sessionId || !beforeSeq || beforeSeq <= 1) return false;
    const { events } = await this.host.call("agents.getSession", {
      sessionId,
      beforeSeq,
      limit,
    });
    // A switch away and back makes a new view of the same session: this page is not its.
    if (
      !this.alive ||
      this.selection !== request ||
      this.displayed !== sessionId
    )
      return false;
    agentStore.setState((state) => ({
      events: this.merge(state.events, sessionId, events),
    }));
    return events.length > 0;
  }

  /** Shows what an earlier view of the session had loaded, then catches up from there. */
  private async resume(sessionId: string, events: AgentEventEnvelope[]) {
    this.displayed = sessionId;
    agentStore.setState({ events });
    try {
      await this.sync();
    } catch (error) {
      if (this.alive && this.displayed === sessionId)
        agentStore.setState({ events: [] });
      throw error;
    }
  }

  /** Refetches the session list and everything after the displayed session's last event. */
  async sync() {
    const sessionId = this.displayed;
    const listing = this.list(agentStore.getState().query);
    const limit = 20_000;
    this.syncing++;
    agentStore.setState({ recovering: true });
    try {
      // Pages follow the host's sequence, not the view: a live event that arrives meanwhile
      // must not move the cursor past events still to be read.
      let afterSeq = lastSeq(agentStore.getState().events);
      for (let more = !!sessionId; sessionId && more && !this.behind;) {
        // Nothing persisted is loaded yet (a first page is still on its way): paging
        // from the start would leave a hole before the newest page, so load that page.
        if (!afterSeq) {
          await this.select(sessionId, false);
          break;
        }
        const { session, events, options } = await this.host.call(
          "agents.getSession",
          { sessionId, afterSeq, limit },
        );
        if (!this.alive || this.displayed !== sessionId) break;
        more = events.length === limit;
        afterSeq = events.at(-1)?.seq ?? afterSeq;
        agentStore.setState((state) => ({
          selected: session,
          sessionOptions: options ?? state.sessionOptions,
          events: this.merge(state.events, sessionId, events),
        }));
      }
    } finally {
      this.syncing--;
      if (this.alive && !this.syncing)
        agentStore.setState({ recovering: false });
    }
    await listing;
  }

  async focusTimeline(sessionId: string, sequence: number) {
    await this.select(sessionId, true, EVENT_WINDOW);
    // Another session was picked meanwhile: there is nothing to focus.
    if (this.displayed !== sessionId) return;
    const request = this.selection;
    // The target may be older than the newest page: page back until it is loaded. Pages
    // no larger than the window keep each loaded page whole when the newest are dropped.
    const oldest = () =>
      agentStore.getState().events.find(({ seq }) => seq !== null)?.seq ?? 0;
    this.jumping = true;
    try {
      if (oldest() > sequence) agentStore.setState({ following: false });
      // Stops when a page did not move the oldest event back (nothing is left to read).
      while (this.selection === request && oldest() > sequence) {
        const before = oldest();
        if (!(await this.earlier(EVENT_WINDOW)) || oldest() >= before) break;
      }
    } finally {
      this.jumping = false;
    }
    if (this.selection !== request) return;
    const events = agentStore.getState().events;
    const target = events.find((entry) => entry.seq === sequence)?.event;
    const resolved =
      target?.type === "permissionResolved"
        ? events.find(
            (entry) =>
              entry.event.type === "permissionRequested" &&
              entry.event.requestId === target.requestId,
          )?.seq
        : undefined;
    agentStore.setState({ focusSeq: undefined });
    requestAnimationFrame(() =>
      agentStore.setState({ focusSeq: resolved ?? sequence }),
    );
  }

  create() {
    if (this.creating) return this.creating;
    this.creating = this.createSession().finally(() => {
      this.creating = undefined;
    });
    return this.creating;
  }

  private async createSession() {
    // A probe in flight (an account or agent was just added) decides which agents
    // there are to choose from: the new chat waits for it instead of using the old list.
    if (!agentStore.getState().adapters.length) await this.refresh();
    else await this.pending;
    const { adapters } = agentStore.getState();
    const preferred = getSetting("agents.defaultAdapter");
    const api = adapters.filter(
      (item) => item.descriptor.kind === "http-api" && item.status.installed,
    );
    const profile = activeEnvironment()?.preferredAgent;
    let adapter = adapters.find(
      ({ descriptor, status }) =>
        descriptor.id ===
          resolveAdapterId(
            profile ?? "",
            getSetting("agents.showCliIntegrations"),
          ) && status.installed,
    );
    if (!adapter && api.length) {
      adapter = await pick({
        placeholder: "Choose an agent",
        items: visibleAdapters(
          adapters,
          getSetting("agents.showCliIntegrations"),
        )
          .filter(({ status }) => status.installed)
          .map((item) => {
            const account = stackStore
              .getState()
              .accounts.find((a) => "api:" + a.id === item.descriptor.id);
            return {
              id: item.descriptor.id,
              label: item.descriptor.name,
              description:
                item.descriptor.kind === "http-api"
                  ? account?.metered === false
                    ? "API chat · Local or non-metered"
                    : "API chat · Metered"
                  : item.descriptor.kind,
              value: item,
            };
          }),
      });
      if (!adapter) return;
    } else if (!adapter) {
      adapter = defaultAdapter(
        adapters,
        preferred,
        getSetting("agents.showCliIntegrations"),
      );
    }
    if (!adapter) throw new Error("No agent adapters are available");
    const persona = builtinPersonas.find(
      ({ id }) => id === getSetting("agents.defaultPersona"),
    );
    const params = {
      workspaceId: this.editor.workspace.id,
      adapterId: adapter.descriptor.id,
      model:
        adapter.descriptor.kind === "acp"
          ? undefined
          : getSetting("agents.defaultModel") || undefined,
      personaId: persona?.id,
      instructions: persona ? wrapPersona(persona.instructions) : undefined,
    };
    let session;
    try {
      session = await this.host.call("agents.createSession", params);
    } catch (error) {
      const request = meteredRequest(error);
      if (!request) throw error;
      if (!(await confirmMetered(request.message))) return;
      session = await this.host.call("agents.createSession", {
        ...params,
        confirmMetered: true,
      });
    }
    if (this.alive) await this.select(session.id);
  }

  async update(params: AgentUpdateParams) {
    try {
      await this.host.call("agents.updateSession", params);
    } catch (error) {
      const request = meteredRequest(error);
      if (!request) throw error;
      if (await confirmMetered(request.message))
        await this.host.call("agents.updateSession", {
          ...params,
          confirmMetered: true,
        });
    }
  }

  async refreshPolicy() {
    if (isCodeshareGuest()) return;
    const policy = await this.host.call("routing.getPolicy", {
      scope: `workspace:${this.editor.workspace.id}`,
    });
    if (this.alive) agentStore.setState({ policy });
  }

  async recommend(
    kind: TaskKind,
    workspaceId = this.editor.workspace.id,
    sessionId?: string,
  ) {
    const result = await this.host.call("routing.recommend", {
      workspaceId,
      task: { kind, needsFileAccess: kind === "edit" },
      ...(sessionId ? { sessionId } : {}),
    });
    if (getSetting("agents.showCliIntegrations")) return result;
    // ACP-first: the CLI integrations are not offered unless they are enabled.
    return {
      ranked: result.ranked.filter((row) => !isCliIntegration(row.adapterId)),
      excluded: result.excluded.filter(
        (row) => !isCliIntegration(row.adapterId),
      ),
    };
  }

  /** The agents that can take over `source`, each with why it is or is not offered. */
  async switchOffer(source: AgentSession, manual: boolean) {
    const policy = agentStore.getState().policy;
    const result = await this.recommend(
      source.taskKind ?? "edit",
      source.workspaceId,
      source.id,
    );
    return offerRows(result, manual, !!policy?.fallback.allowMetered);
  }

  /** The handoff package as the host would build it now, before any edits. */
  handoffPreview(sessionId: string) {
    return this.host.call("agents.handoffPreview", { sessionId });
  }

  /** The stored handoffs from or to the session. */
  async handoffs(sessionId: string) {
    return (await this.host.call("agents.handoffs", { sessionId })).handoffs;
  }

  /** `fallback`: taken from the offer after an error, so the policy's fallback rules apply. */
  async handoff(
    sessionId: string,
    toAdapterId: string,
    fallback = false,
    edits?: HandoffEdits,
  ) {
    const params = { sessionId, toAdapterId, fallback, edits };
    let session;
    try {
      session = await this.host.call("agents.handoff", params);
    } catch (error) {
      const request = meteredRequest(error);
      if (!request) throw error;
      if (!(await confirmMetered(request.message))) return false;
      session = await this.host.call("agents.handoff", {
        ...params,
        confirmMetered: true,
      });
    }
    if (this.alive) await this.select(session.id);
    return true;
  }

  async send(text: string, context: ContextItem[]) {
    // A probe in flight (Refresh Adapters, a sign-in) decides whether the adapter is ready.
    await this.pending;
    const { selected, adapters } = agentStore.getState();
    if (!selected || !text.trim()) return false;
    const adapter = adapters.find(
      ({ descriptor }) => descriptor.id === selected.adapterId,
    );
    if (
      !adapter?.status.installed ||
      (adapter.status.auth.state !== "authenticated" &&
        (adapter.descriptor.kind !== "acp" ||
          adapter.status.auth.state !== "unknown"))
    ) {
      agentStore.setState({
        error: !adapter?.status.installed
          ? selected.adapterId.startsWith("api:")
            ? "API account unavailable."
            : "This adapter is not installed."
          : "Sign in through the vendor CLI before sending.",
      });
      return false;
    }
    agentStore.setState({ error: undefined });
    const params = { sessionId: selected.id, text, context };
    try {
      await this.host.call("agents.send", params);
      return true;
    } catch (error) {
      const fault = HostError.from(error);
      const details = fault.details;
      if (
        fault.code === "conflict" &&
        details &&
        typeof details === "object" &&
        "limit" in details &&
        "limitUsd" in details &&
        "spentUsd" in details &&
        (details.limit === "daily" || details.limit === "monthly") &&
        typeof details.limitUsd === "number" &&
        typeof details.spentUsd === "number"
      ) {
        const answer = await confirm({
          title: "Spending limit reached",
          body: `Your ${details.limit} limit is ${usd(details.limitUsd)}. Metered API spending is ${usd(details.spentUsd)}.`,
          actions: [
            { id: "send", label: "Send Anyway", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
          cancelId: "cancel",
        });
        if (answer !== "send") return false;
        try {
          await this.host.call("agents.send", {
            ...params,
            overrideSpendingLimit: true,
          });
          return true;
        } catch (error) {
          agentStore.setState({ error: HostError.from(error).message });
          return false;
        }
      }
      agentStore.setState({ error: fault.message });
      return false;
    }
  }

  async cancel() {
    const sessionId = this.displayed;
    if (sessionId) await this.host.call("agents.cancel", { sessionId });
  }

  async respond(requestId: string, decision: Decision, optionId?: string) {
    const sessionId = this.displayed;
    if (sessionId)
      await this.host.call("agents.respondPermission", {
        sessionId,
        requestId,
        decision,
        optionId,
      });
  }

  async respondActive(decision: Decision) {
    const events = agentStore.getState().events;
    const resolved = new Set(
      events.flatMap(({ event }) =>
        event.type === "permissionResolved" ? [event.requestId] : [],
      ),
    );
    const request = [...events]
      .reverse()
      .find(
        ({ event }) =>
          event.type === "permissionRequested" &&
          !resolved.has(event.requestId),
      )?.event;
    if (request?.type === "permissionRequested")
      await this.respond(request.requestId, decision);
  }

  async remove(session: AgentSession) {
    const answer = await confirm({
      title: `Delete “${session.title}”?`,
      body: "This permanently removes the stored conversation.",
      cancelId: "cancel",
      actions: [
        { id: "delete", label: "Delete", variant: "primary" },
        { id: "cancel", label: "Cancel" },
      ],
    });
    if (answer !== "delete") return;
    await this.host.call("agents.deleteSession", { sessionId: session.id });
    if (this.displayed === session.id) {
      this.displayed = undefined;
      this.selection++;
      agentStore.setState({ selected: undefined, events: [] });
      updateWorkspaceState(this.host, this.editor.workspace, "agents", {});
    }
    await this.list(agentStore.getState().query);
  }

  async export(session: AgentSession, format: ExportFormat) {
    const name = `agent-session-${session.id.slice(0, 8)}.${format === "markdown" ? "md" : "json"}`;
    const root = this.editor.workspace.rootPath;
    const sep = root.startsWith("/") ? "/" : "\\";
    const path = root + (root.endsWith(sep) ? "" : sep) + name;
    const { content } = await this.host.call("agents.exportSession", {
      sessionId: session.id,
      format,
    });
    let old;
    try {
      old = await this.host.call("fs.readFile", { path });
    } catch (error) {
      if (HostError.from(error).code !== "not_found") throw error;
    }
    if (old) {
      if (
        (await confirm({
          title: `Overwrite ${name}?`,
          body: null,
          cancelId: "cancel",
          actions: [
            { id: "overwrite", label: "Overwrite", variant: "primary" },
            { id: "cancel", label: "Cancel" },
          ],
        })) !== "overwrite"
      )
        return;
    } else {
      await this.host.call("fs.createFile", { path });
      old = await this.host.call("fs.readFile", { path });
    }
    await this.host.call("fs.writeFile", {
      path,
      content,
      expectedHash: old.hash,
    });
    this.editor.open(path);
  }

  async installAdapter(adapter: AgentAdapterInfo) {
    const terminal = this.terminal();
    const hint = adapter.status.installHint;
    const packageName =
      hint?.kind === "npm_package"
        ? hint.package
        : adapter.descriptor.npmPackage;
    if (hint?.kind === "npm_package" && hint.nodeRequired)
      throw new Error(
        "Node.js is required to install this adapter. Install Node.js (it includes npm), then refresh the agents.",
      );
    if (!terminal || !packageName)
      throw new Error("Open a workspace terminal to install this adapter.");
    try {
      await terminal.spawnProgram(
        "npm",
        ["install", "-g", packageName],
        `npm install -g ${packageName}`,
      );
    } catch (error) {
      if (HostError.from(error).code === "not_found")
        throw new Error("npm is not available on the host PATH.", {
          cause: error,
        });
      throw error;
    }
  }

  /** A new terminal in an agent's directory (a mission or arena worktree). */
  async openTerminal(cwd: string) {
    const terminal = this.terminal();
    if (!terminal) throw new Error("Open a workspace terminal first.");
    await terminal.spawn(undefined, false, cwd);
  }

  async signIn(adapter: AgentAdapterInfo) {
    const terminal = this.terminal();
    if (!terminal || !adapter.status.installed)
      throw new Error("Install the vendor CLI before signing in.");
    const commands: Record<string, { name: string; args: string[] }> = {
      "claude-code": { name: "claude", args: ["auth", "login"] },
      codex: { name: "codex", args: ["login"] },
      "devin-acp": { name: "devin", args: ["auth", "login"] },
      "cursor-acp": { name: "cursor-agent", args: ["login"] },
      "antigravity-acp": { name: "agy", args: ["acp", "--login"] },
      // Sign-in belongs to the vendor's own CLI; these are its documented commands.
      "opencode-acp": { name: "opencode", args: ["auth", "login"] },
      "grok-acp": { name: "grok", args: ["login"] },
    };
    const command = commands[adapter.descriptor.id];
    if (!command) throw new Error("This tool handles sign-in in its own CLI.");
    await terminal.spawnProgram(
      adapter.status.executablePath ?? command.name,
      command.args,
      `${adapter.descriptor.name} Sign In`,
    );
  }
}
