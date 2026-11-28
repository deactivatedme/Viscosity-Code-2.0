import type { HostConnection } from "../../host/connection";
import { showError } from "../../shell/toasts";
import type { ReadyDocument } from "./documents";

export class Recovery {
  private timers = new Map<string, ReturnType<typeof setTimeout>>();
  private writes = new Map<string, Promise<unknown>>();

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
    return this.enqueue(path, () =>
      this.host.call("recovery.delete", {
        workspaceId: this.workspaceId,
        path,
      }),
    );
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
    void this.enqueue(path, () =>
      this.host.call("recovery.put", {
        workspaceId: this.workspaceId,
        path,
        content,
        baseHash,
      }),
    );
  }

  private enqueue(path: string, write: () => Promise<unknown>) {
    const last = this.writes.get(path);
    const next = (last ? last.then(write) : write()).catch(showError);
    this.writes.set(path, next);
    void next.then(() => {
      if (this.writes.get(path) === next) this.writes.delete(path);
    });
    return next;
  }
}
