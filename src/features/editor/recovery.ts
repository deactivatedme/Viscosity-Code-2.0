import { SingleFlight } from "../../host/singleFlight";
import type { HostConnection } from "../../host/connection";
import { showError } from "../../shell/toasts";
import type { ReadyDocument } from "./documents";

type Snapshot = { content: string; baseHash: string | null } | null;

export class Recovery {
  private timers = new Map<string, ReturnType<typeof setTimeout>>();
  private writes = new Map<string, SingleFlight<Snapshot>>();

  constructor(
    private host: HostConnection,
    private workspaceId: string,
    private document: (path: string) => ReadyDocument | undefined,
  ) {}

  changed(path: string) {
    this.cancel(path);
    this.timers.set(
      path,
      setTimeout(() => this.flush(path), 1000),
    );
  }

  flushAll() {
    for (const path of this.timers.keys()) this.flush(path);
  }

  forget(path: string) {
    this.cancel(path);
    return this.enqueue(path, null);
  }

  private cancel(path: string) {
    clearTimeout(this.timers.get(path));
    this.timers.delete(path);
  }

  private flush(path: string) {
    this.cancel(path);
    const doc = this.document(path);
    if (!doc?.dirty) return;
    const content = doc.model.getValue();
    const baseHash = doc.diskHash;
    void this.enqueue(path, { content, baseHash });
  }

  private enqueue(path: string, snapshot: Snapshot) {
    let queue = this.writes.get(path);
    if (!queue) {
      const key = { workspaceId: this.workspaceId, path };
      queue = new SingleFlight<Snapshot>(
        (value) =>
          value === null
            ? this.host.call("recovery.delete", key)
            : this.host.call("recovery.put", { ...key, ...value }),
        (previous, next) =>
          previous !== null && next !== null ? next : undefined,
        showError,
      );
      this.writes.set(path, queue);
    }
    const current = queue;
    const done = current.push(snapshot);
    void done.then(() => {
      if (current.idle && this.writes.get(path) === current)
        this.writes.delete(path);
    });
    return done;
  }
}
