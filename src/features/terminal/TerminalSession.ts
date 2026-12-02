import { SingleFlight } from "../../host/singleFlight";
import { activeEnvironment, profileDirectory } from "../environments/settings";
import { lspStore } from "../lsp/store";
import { pick } from "../../design/primitives/QuickPick";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { PtySignal } from "../../protocol/generated/PtySignal";
import type { PtySpawnParams } from "../../protocol/generated/PtySpawnParams";
import type { PtyData } from "../../protocol/generated/PtyData";
import type { PtyExit } from "../../protocol/generated/PtyExit";
import type { PtyInfo } from "../../protocol/generated/PtyInfo";
import type { ShellInfo } from "../../protocol/generated/ShellInfo";
import type { Workspace } from "../../protocol/generated/Workspace";
import { getContext, setContext } from "../../shell/contexts";
import { showError } from "../../shell/toasts";
import {
  effectiveSetting,
  getSetting,
  setSetting,
  settingsStore,
} from "../settings/settingsStore";
import {
  flushWorkspaceState,
  objectState,
  updateWorkspaceState,
} from "../workspace/workspaceState";
import {
  activeTab,
  addTab,
  closePane,
  cycleTab,
  emptyLayout,
  renameTab,
  restoreLayout,
  selectTab,
  serializeLayout,
  splitPane,
} from "./layout";
import type { TerminalLayout } from "./layout";
import { decodeBytes, dedupeChunk, mergeTerminalInput } from "./output";
import { allowed, missingPermission } from "../codeshare/store";
import { terminalStore } from "./terminalStore";

interface PaneView {
  focus(): void;
  write(data: string | Uint8Array): void;
  input(data: string): void;
  bufferSummary(): { rows: number; cols: number; firstLines: string[] };
  clear(): void;
  copy(): Promise<void>;
  paste(): Promise<void>;
}

interface Stream {
  view: PaneView;
  queued: PtyData[] | null;
  offset: number;
  exited: boolean;
}

export class TerminalSession {
  private alive = true;
  private initializing: Promise<void>;
  private launchInProgress = false;
  lastSpawnError: HostError | null = null;
  private sessions = new Map<string, PtyInfo>();
  private exitEvents = new Map<string, PtyExit>();
  private streams = new Map<string, Stream>();
  private writes = new Map<string, SingleFlight<string>>();
  private stop: (() => void)[];
  private focusNext: string | undefined;
  private heightTimer: ReturnType<typeof setTimeout> | undefined;
  private queuedHeight: number | undefined;
  private layoutWrites: Promise<void> = Promise.resolve();
  private closing = new Set<string>();
  private inputRefused = new Set<string>();

  constructor(
    private host: HostConnection,
    public workspace: Workspace,
    private separator: "/" | "\\",
    private focusEditor: () => void,
  ) {
    const visible = getSetting("layout.panelVisible");
    terminalStore.setState({
      layout: emptyLayout(),
      sessions: new Map(),
      visible,
      mounted: visible,
      height: getSetting("layout.panelHeight"),
      renameId: null,
    });
    this.stop = [
      host.on("pty.data", (event) => this.data(event)),
      host.on("pty.exit", (event) => this.exit(event)),
      // Output events were dropped: ask each shown terminal for what follows its offset.
      host.on("host.eventsLost", () => {
        for (const [id, stream] of this.streams)
          if (!stream.queued && !stream.exited) this.replay(id, stream);
      }),
      settingsStore.subscribe((state, previous) => {
        const visible = effectiveSetting(state, "layout.panelVisible");
        const height = effectiveSetting(state, "layout.panelHeight");
        if (visible !== effectiveSetting(previous, "layout.panelVisible")) {
          this.visibility(visible);
        }
        if (
          height !== effectiveSetting(previous, "layout.panelHeight") &&
          this.queuedHeight === undefined
        ) {
          terminalStore.setState({ height });
        }
      }),
    ];
    window.addEventListener("pagehide", this.flush);
    this.initializing = this.restore().catch(showError);
  }

  get layout() {
    return terminalStore.getState().layout;
  }
  get tab() {
    return activeTab(this.layout);
  }
  get paneId() {
    return this.tab?.activePaneId;
  }

  private async restore() {
    const { sessions } = await this.host.call("pty.list", {});
    if (!this.alive) return;
    const root = this.workspace.rootPath;
    const prefix = root.endsWith(this.separator) ? root : root + this.separator;
    const owned = sessions.filter(
      ({ cwd }) => cwd === root || cwd.startsWith(prefix),
    );
    for (const record of owned) this.record(record);
    const saved = objectState(
      objectState(this.workspace.state).terminal,
    ).layout;
    const restored = restoreLayout(saved, [...this.sessions.values()]);
    terminalStore.setState({
      layout: restored,
      sessions: new Map(this.sessions),
    });
    if (!restored.tabs.length) this.show(false, false);
  }

  private record(info: PtyInfo) {
    const exit = this.exitEvents.get(info.ptyId);
    this.sessions.set(
      info.ptyId,
      exit ? { ...info, exited: true, exitCode: exit.exitCode } : info,
    );
  }

  private update(layout: TerminalLayout) {
    if (!this.alive || layout === this.layout) return;
    terminalStore.setState({ layout });
    const existing = objectState(objectState(this.workspace.state).terminal);
    updateWorkspaceState(this.host, this.workspace, "terminal", {
      ...existing,
      layout: serializeLayout(layout),
    });
  }

  private visibility(visible: boolean) {
    if (!visible) setContext("terminalFocus", false);
    terminalStore.setState((state) => ({
      visible,
      mounted: visible || state.mounted,
    }));
  }

  show(visible: boolean, focus = true) {
    if (visible) lspStore.setState({ panel: null });
    if (!this.alive) return;
    const previous = terminalStore.getState().visible;
    if (!visible) this.focusNext = undefined;
    if (visible !== previous) {
      this.visibility(visible);
      const { workspace, workspaceScope } = settingsStore.getState();
      const scope =
        workspace["layout.panelVisible"] !== undefined && workspaceScope
          ? workspaceScope
          : "user";
      this.layoutWrites = this.layoutWrites
        .then(() => setSetting("layout.panelVisible", visible, scope))
        .catch(showError);
    }
    if (visible && focus) this.focusActive();
    else if (!visible && focus) this.focusEditor();
  }

  togglePanel() {
    this.show(!!lspStore.getState().panel || !terminalStore.getState().visible);
  }

  async toggleTerminal() {
    if (getContext("terminalFocus")) {
      this.show(false);
      return;
    }
    await this.initializing;
    if (!this.alive) return;
    if (!this.paneId) await this.spawn();
    else this.show(true);
  }

  resizePanel(height: number) {
    if (!this.alive) return;
    terminalStore.setState({ height });
    this.queuedHeight = height;
    clearTimeout(this.heightTimer);
    this.heightTimer = setTimeout(this.persistHeight, 300);
  }

  private persistHeight = () => {
    clearTimeout(this.heightTimer);
    const height = this.queuedHeight;
    if (height === undefined) return;
    this.queuedHeight = undefined;
    this.layoutWrites = this.layoutWrites
      .then(() => setSetting("layout.panelHeight", height))
      .catch(showError);
  };

  focusActive() {
    const id = this.paneId;
    if (!id) return;
    this.focusNext = id;
    // A tab or the panel may still be hidden until React commits.
    requestAnimationFrame(() => {
      if (
        !this.alive ||
        this.focusNext !== id ||
        !terminalStore.getState().visible
      )
        return;
      const view = this.streams.get(id)?.view;
      if (view) {
        this.focusNext = undefined;
        view.focus();
      }
    });
  }

  activate(id: string, pane?: string, focus = true) {
    this.update(selectTab(this.layout, id, pane));
    if (focus) this.focusActive();
  }

  cycle(step: -1 | 1) {
    this.update(cycleTab(this.layout, step));
    this.focusActive();
  }

  resizeSplit(id: string, sizes: number[]) {
    this.update({
      ...this.layout,
      tabs: this.layout.tabs.map((tab) =>
        tab.id === id ? { ...tab, sizes } : tab,
      ),
    });
  }

  /** Codeshare guest: one tab per terminal the host shares. */
  async syncShared() {
    await this.initializing;
    const { sessions } = await this.host.call("pty.list", {});
    if (!this.alive) return;
    const ids = new Set(sessions.map((info) => info.ptyId));
    let layout = this.layout;
    for (const info of sessions) {
      this.record(info);
      if (!layout.tabs.some((tab) => tab.panes.includes(info.ptyId)))
        layout = addTab(layout, info);
    }
    for (const id of [...this.sessions.keys()])
      if (!ids.has(id)) {
        this.sessions.delete(id);
        layout = closePane(layout, id);
      }
    terminalStore.setState({ sessions: new Map(this.sessions) });
    this.update(layout);
    this.show(layout.tabs.length > 0, false);
  }

  async chooseShell() {
    const { shells } = await this.host.call("pty.shells", {});
    if (!shells.length)
      throw new HostError("not_found", "No terminal shells are installed");
    const shell = await pick({
      placeholder: "Choose a shell",
      items: shells.map((shell) => ({
        id: shell.id,
        label: shell.name,
        description: shell.path,
        hint: shell.isDefault ? "Default" : undefined,
        value: shell,
      })),
    });
    if (shell) await this.spawn(shell);
  }

  private async requestSpawn(params: PtySpawnParams) {
    this.lastSpawnError = null;
    try {
      return await this.host.call("pty.spawn", params);
    } catch (error) {
      this.lastSpawnError = HostError.from(error);
      throw error;
    }
  }

  async spawnProgram(program: string, args: string[], name: string) {
    await this.initializing;
    if (!this.alive) return;
    const info = await this.requestSpawn({
      program,
      args,
      name,
      cwd: this.workspace.rootPath,
      cols: 80,
      rows: 24,
    });
    if (!this.alive) return;
    this.record(info);
    terminalStore.setState({ sessions: new Map(this.sessions) });
    this.update(addTab(this.layout, info));
    this.show(true);
  }

  async spawn(shell?: ShellInfo, split = false, cwd?: string) {
    if (this.launchInProgress) return;
    this.launchInProgress = true;
    try {
      await this.initializing;
      if (!this.alive) return;
      const tab = split ? this.tab : undefined;
      const source = tab ? this.sessions.get(tab.activePaneId) : undefined;
      if (split && (!tab || !source)) return;
      const { shells } = await this.host.call("pty.shells", {});
      const profile = activeEnvironment();
      const settings = profile?.shellId ?? getSetting("terminal.defaultShell");
      const chosen =
        shell ??
        (source
          ? shells.find(({ path }) => path === source.program)
          : shells.find(({ id }) => id === settings));
      const info = await this.requestSpawn({
        ...(chosen
          ? { shellId: chosen.id }
          : source
            ? { program: source.program, name: source.name }
            : {}),
        cwd:
          cwd ??
          source?.cwd ??
          profileDirectory(
            this.workspace.rootPath,
            this.workspace.rootPath.startsWith("/") ? "/" : "\\",
            profile?.cwd,
          ),
        env: profile?.env ?? undefined,
        cols: source?.cols ?? 80,
        rows: source?.rows ?? 24,
      });
      if (!this.alive) return; // The next attachment can recover the session from pty.list.
      this.record(info);
      terminalStore.setState({ sessions: new Map(this.sessions) });
      const current =
        tab && source
          ? this.layout.tabs.find(
              ({ id, panes }) => id === tab.id && panes.includes(source.ptyId),
            )
          : undefined;
      this.update(
        current && source
          ? splitPane(this.layout, current.id, source.ptyId, info.ptyId)
          : addTab(this.layout, info),
      );
      this.show(true);
    } finally {
      this.launchInProgress = false;
    }
  }

  /** Signals the active terminal's foreground process group (the job in front, else the shell). */
  async signal(signal: PtySignal) {
    const id = this.paneId;
    if (id) await this.host.call("pty.signal", { ptyId: id, signal });
  }

  async closePane(id: string) {
    if (this.closing.has(id)) return;
    this.closing.add(id);
    try {
      await this.writes.get(id)?.close("drop");
      this.writes.delete(id);
      await this.host.call("pty.close", { ptyId: id });
      if (!this.alive) return;
      this.sessions.delete(id);
      this.exitEvents.delete(id);
      terminalStore.setState({ sessions: new Map(this.sessions) });
      this.update(closePane(this.layout, id));
      if (!this.layout.tabs.length) this.show(false);
      else this.focusActive();
    } finally {
      this.closing.delete(id);
    }
  }

  async closeTab(id: string) {
    const tab = this.layout.tabs.find((tab) => tab.id === id);
    if (tab) for (const pane of tab.panes) await this.closePane(pane);
  }

  startRename(id = this.tab?.id) {
    if (id) terminalStore.setState({ renameId: id });
  }

  rename(id: string, name?: string) {
    if (name !== undefined) this.update(renameTab(this.layout, id, name));
    terminalStore.setState({ renameId: null });
    this.focusActive();
  }

  title(id: string, value: string) {
    const tab = this.layout.tabs.find(
      ({ activePaneId }) => activePaneId === id,
    );
    if (tab) this.update(renameTab(this.layout, tab.id, value, false));
  }

  bind(id: string, view: PaneView) {
    const stream: Stream = { view, queued: [], offset: 0, exited: false };
    this.streams.set(id, stream);
    this.replay(id, stream);
    if (this.focusNext === id) this.focusActive();
    return () => {
      if (this.streams.get(id) === stream) this.streams.delete(id);
    };
  }

  /** Writes the stored output after the stream's offset; live data waits meanwhile. */
  private replay(id: string, stream: Stream) {
    stream.queued = [];
    void this.host
      .call("pty.attach", { ptyId: id })
      .then((replay) => {
        if (this.streams.get(id) !== stream) return;
        const chunk = dedupeChunk(
          stream.offset,
          replay.offset,
          decodeBytes(replay.dataBase64),
        );
        if (chunk.bytes.length) stream.view.write(chunk.bytes);
        stream.offset = Math.max(chunk.nextOffset, replay.nextOffset);
      })
      .catch((error: unknown) => {
        if (this.streams.get(id) === stream) showError(error);
      })
      .finally(() => {
        if (this.streams.get(id) !== stream) return;
        const queued = stream.queued ?? [];
        stream.queued = null;
        for (const event of queued) this.data(event);
        this.showExit(id, stream);
      });
  }

  private data(event: PtyData) {
    const stream = this.streams.get(event.ptyId);
    if (!stream || stream.exited) return;
    if (stream.queued) {
      stream.queued.push(event);
      return;
    }
    try {
      const chunk = dedupeChunk(
        stream.offset,
        event.offset,
        decodeBytes(event.dataBase64),
      );
      stream.offset = chunk.nextOffset;
      if (chunk.bytes.length) stream.view.write(chunk.bytes);
    } catch (error) {
      showError(error);
    }
  }

  private exit(event: PtyExit) {
    this.exitEvents.set(event.ptyId, event);
    void this.writes.get(event.ptyId)?.close("drop");
    this.writes.delete(event.ptyId);
    if (this.exitEvents.size > 256) {
      const first = this.exitEvents.keys().next().value;
      if (first !== undefined) this.exitEvents.delete(first);
    }
    const info = this.sessions.get(event.ptyId);
    if (info) {
      this.record(info);
      terminalStore.setState({ sessions: new Map(this.sessions) });
    }
    const stream = this.streams.get(event.ptyId);
    if (stream) this.showExit(event.ptyId, stream);
  }

  private showExit(id: string, stream: Stream) {
    if (stream.exited || stream.queued || !this.sessions.get(id)?.exited)
      return;
    stream.exited = true;
    const event = this.exitEvents.get(id);
    const code = event?.exitCode ?? this.sessions.get(id)?.exitCode;
    const message = event?.signal
      ? `process terminated by signal ${event.signal}`
      : code == null
        ? "process exited"
        : `process exited with code ${code}`;
    stream.view.write(`\r\n\x1b[2m[${message}]\x1b[0m\r\n`);
  }

  write(id: string, data: string) {
    if (
      !this.alive ||
      !this.sessions.get(id) ||
      this.sessions.get(id)?.exited ||
      this.closing.has(id)
    )
      return;
    if (!allowed("terminal")) {
      // A Codeshare guest without terminal input sees the output only.
      if (!this.inputRefused.has(id)) {
        this.inputRefused.add(id);
        this.streams
          .get(id)
          ?.view.write(
            `\r\n\x1b[2m[${missingPermission("terminal")}]\x1b[0m\r\n`,
          );
      }
      return;
    }
    let writer = this.writes.get(id);
    if (!writer) {
      writer = new SingleFlight(
        async (input: string) => {
          if (
            this.alive &&
            this.sessions.has(id) &&
            !this.sessions.get(id)?.exited
          )
            await this.host.call("pty.write", { ptyId: id, data: input });
        },
        mergeTerminalInput,
        (error) => {
          if (
            this.alive &&
            !this.sessions.get(id)?.exited &&
            !this.closing.has(id)
          )
            showError(error);
        },
      );
      this.writes.set(id, writer);
    }
    void writer.push(data);
  }

  async resize(id: string, cols: number, rows: number) {
    const previous = this.sessions.get(id);
    if (
      !this.alive ||
      !previous ||
      previous.exited ||
      this.closing.has(id) ||
      (previous.cols === cols && previous.rows === rows)
    )
      return;
    // Guests without terminal input follow the host's size.
    if (!allowed("terminal")) return;
    const requested = { ...previous, cols, rows };
    this.sessions.set(id, requested);
    try {
      await this.host.call("pty.resize", { ptyId: id, cols, rows });
    } catch (error) {
      if (this.sessions.get(id) === requested) this.sessions.set(id, previous);
      if (this.alive && !this.closing.has(id)) showError(error);
    }
  }

  get activeProgram() {
    const id = this.paneId;
    return id ? this.sessions.get(id)?.program : undefined;
  }

  get activeView() {
    return this.paneId ? this.streams.get(this.paneId)?.view : undefined;
  }

  private flush = () => {
    this.persistHeight();
    void flushWorkspaceState(this.host, this.workspace.id);
  };

  dispose() {
    this.alive = false;
    for (const writer of this.writes.values()) void writer.close("drop");
    this.writes.clear();
    this.flush();
    this.stop.forEach((stop) => stop());
    window.removeEventListener("pagehide", this.flush);
    this.streams.clear();
    setContext("terminalFocus", false);
  }
}
