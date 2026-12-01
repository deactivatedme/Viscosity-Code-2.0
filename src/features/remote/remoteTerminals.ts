import { create } from "zustand";
import { SingleFlight } from "../../host/singleFlight";
import type { HostConnection } from "../../host/connection";
import type { RemoteTerminalId } from "../../protocol/generated/RemoteTerminalId";
import type { RemoteTerminalData } from "../../protocol/generated/RemoteTerminalData";
import type { RemoteTerminalExit } from "../../protocol/generated/RemoteTerminalExit";
import { showError } from "../../shell/toasts";
import {
  decodeBytes,
  dedupeChunk,
  mergeTerminalInput,
} from "../terminal/output";

type Item = RemoteTerminalId & { label: string };
type View = { focus(): void; write(data: string | Uint8Array): void };
type State = { view: View; next: number; queue: RemoteTerminalData[] | null };
export const remoteTerminalStore = create<{ tabs: Item[]; active?: string }>(
  () => ({ tabs: [] }),
);

export class RemoteTerminals {
  private readonly states = new Map<string, State>();
  private readonly exits = new Map<string, RemoteTerminalExit>();
  private readonly writes = new Map<string, SingleFlight<string>>();
  private readonly closing = new Set<string>();
  private readonly stops: (() => void)[];

  constructor(private readonly host: HostConnection) {
    this.stops = [
      host.on("servers.terminal.data", (event) => this.data(event)),
      host.on("servers.terminal.exit", (event) => {
        this.exits.set(event.terminalId, event);
        void this.writes.get(event.terminalId)?.close("drop");
        this.writes.delete(event.terminalId);
        this.exit(event.terminalId);
      }),
      // Output events were dropped: ask each shown terminal for what follows its offset.
      host.on("host.eventsLost", () => {
        for (const [id, state] of this.states)
          if (!state.queue && !this.exits.has(id)) this.replay(id, state);
      }),
    ];
    void this.rediscover().catch(showError);
  }
  /**
   * Finds the SSH terminals still running in the host and shows a tab for each that has
   * none, so they survive a reload of this page.
   */
  async rediscover() {
    const [profiles, states] = await Promise.all([
      this.host.call("servers.list", {}),
      this.host.call("servers.connections", {}),
    ]);
    for (const { connectionId, serverId, state } of states) {
      if (state !== "connected") continue;
      const name = profiles.find(({ id }) => id === serverId)?.options.name;
      const running = await this.host.call("servers.terminal.list", {
        connectionId,
      });
      remoteTerminalStore.setState(({ tabs, active }) => {
        const found = running
          .filter(
            (item) => !tabs.some((tab) => tab.terminalId === item.terminalId),
          )
          .map(({ terminalId }) => ({
            connectionId,
            terminalId,
            label: `${name ?? "Server"}: shell`,
          }));
        return {
          tabs: [...tabs, ...found],
          active: active ?? found[0]?.terminalId,
        };
      });
    }
  }
  dispose() {
    this.stops.forEach((stop) => stop());
    for (const writer of this.writes.values()) void writer.close("drop");
    this.writes.clear();
  }

  async open(connectionId: string, label: string, directory?: string) {
    const terminal = await this.host.call("servers.terminal.spawn", {
      connectionId,
      directory,
      cols: 80,
      rows: 24,
    });
    remoteTerminalStore.setState(({ tabs }) => ({
      tabs: [...tabs, { ...terminal, label }],
      active: terminal.terminalId,
    }));
  }
  private item(id: string) {
    return remoteTerminalStore
      .getState()
      .tabs.find(({ terminalId }) => terminalId === id);
  }
  async close(id: string) {
    const item = this.item(id);
    if (!item || this.closing.has(id)) return;
    this.closing.add(id);
    try {
      await this.writes.get(id)?.close("drop");
      this.writes.delete(id);
      if (!this.exits.has(id))
        await this.host.call("servers.terminal.close", {
          connectionId: item.connectionId,
          terminalId: id,
        });
    } finally {
      this.closing.delete(id);
    }
    remoteTerminalStore.setState(({ tabs, active }) => {
      const next = tabs.filter(({ terminalId }) => terminalId !== id);
      return {
        tabs: next,
        active: active === id ? next.at(-1)?.terminalId : active,
      };
    });
    this.exits.delete(id);
  }
  activate(_tab: string, id: string, focus: boolean) {
    remoteTerminalStore.setState({ active: id });
    if (focus) this.states.get(id)?.view.focus();
  }
  bind(id: string, view: View) {
    const state: State = { view, next: 0, queue: null };
    this.states.set(id, state);
    this.replay(id, state);
    requestAnimationFrame(() => {
      if (remoteTerminalStore.getState().active === id) view.focus();
    });
    return () => {
      if (this.states.get(id) === state) this.states.delete(id);
    };
  }
  /** Writes the stored output after the offset already shown; live data waits meanwhile. */
  private replay(id: string, state: State) {
    const item = this.item(id);
    state.queue = [];
    if (item)
      void this.host
        .call("servers.terminal.attach", {
          connectionId: item.connectionId,
          terminalId: id,
        })
        .then((history) => {
          if (this.states.get(id) !== state) return;
          const chunk = dedupeChunk(
            state.next,
            history.offset,
            decodeBytes(history.dataBase64),
          );
          state.view.write(chunk.bytes);
          state.next = Math.max(chunk.nextOffset, history.nextOffset);
        })
        .catch((error: unknown) => {
          if (!this.exits.has(id)) showError(error);
        })
        .finally(() => {
          if (this.states.get(id) !== state) return;
          const queue = state.queue ?? [];
          state.queue = null;
          queue.forEach((event) => this.data(event));
          this.exit(id);
        });
  }
  private data(event: RemoteTerminalData) {
    const state = this.states.get(event.terminalId);
    if (!state) return;
    if (state.queue) {
      state.queue.push(event);
      return;
    }
    const bytes = dedupeChunk(
      state.next,
      event.offset,
      decodeBytes(event.dataBase64),
    );
    if (bytes) {
      state.next = bytes.nextOffset;
      state.view.write(bytes.bytes);
    }
  }
  private exit(id: string) {
    const exit = this.exits.get(id);
    const state = this.states.get(id);
    if (!exit || !state || state.queue) return;
    state.view.write(
      exit.reason
        ? `\r\n[${exit.reason}]\r\n`
        : `\r\n[process exited${exit.exitCode === null ? "" : ` with code ${exit.exitCode}`}]\r\n`,
    );
  }
  write(id: string, data: string) {
    const item = this.item(id);
    if (!item || this.exits.has(id) || this.closing.has(id)) return;
    let writer = this.writes.get(id);
    if (!writer) {
      writer = new SingleFlight(
        (input: string) =>
          this.host.call("servers.terminal.write", {
            connectionId: item.connectionId,
            terminalId: id,
            data: input,
          }),
        mergeTerminalInput,
        (error) => {
          if (!this.exits.has(id) && !this.closing.has(id)) showError(error);
        },
      );
      this.writes.set(id, writer);
    }
    void writer.push(data);
  }
  async resize(id: string, cols: number, rows: number) {
    const item = this.item(id);
    if (item && !this.exits.has(id) && !this.closing.has(id))
      await this.host
        .call("servers.terminal.resize", {
          connectionId: item.connectionId,
          terminalId: id,
          cols,
          rows,
        })
        .catch(showError);
  }
  title() {}
}
