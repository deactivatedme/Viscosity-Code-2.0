import { text } from "../voice/strings";
import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { ReadFileResult } from "../../protocol/generated/ReadFileResult";
import { showError } from "../../shell/toasts";
import { getSetting } from "../settings/settingsStore";
import { objectState } from "../workspace/workspaceState";
import type { ReadyDocument } from "./documents";
import { EditorDocuments } from "./EditorDocuments";
import { fileName } from "./groups";

interface Encoding {
  encoding: string;
  hasBom: boolean;
}
interface DiskVersion {
  hash: string;
  mtimeMs: number;
}
export const CANCEL = { id: "cancel", label: "Cancel" };
const RELOAD = { id: "reload", label: "Reload From Disk" };

export abstract class EditorSaves extends EditorDocuments {
  protected saves = new Map<string, Promise<boolean>>();
  protected diskVersions = new Map<string, DiskVersion>();
  protected autoSaveTimers = new Map<string, ReturnType<typeof setTimeout>>();
  abstract format(doc?: ReadyDocument): Promise<void>;
  abstract compare(path: string): Promise<void>;
  protected abstract replaceFromDisk(
    doc: ReadyDocument,
    result: ReadFileResult,
  ): void;

  protected scheduleAutoSave(path: string) {
    clearTimeout(this.autoSaveTimers.get(path));
    this.autoSaveTimers.delete(path);
    const doc = this.ready(path);
    if (
      !doc?.dirty ||
      doc.external ||
      getSetting("files.autoSave") !== "afterDelay"
    )
      return;
    this.autoSaveTimers.set(
      path,
      setTimeout(() => {
        this.autoSaveTimers.delete(path);
        void this.save(path, { automatic: true });
      }, getSetting("files.autoSaveDelay")),
    );
  }

  focusLost(path: string) {
    const doc = this.ready(path);
    if (
      doc?.dirty &&
      !doc.external &&
      getSetting("files.autoSave") === "onFocusChange"
    ) {
      void this.save(path, { automatic: true });
    }
  }

  save(
    path: string,
    options: {
      automatic?: boolean;
      restore?: boolean;
      encoding?: Encoding;
    } = {},
  ): Promise<boolean> {
    const pending = this.saves.get(path);
    if (pending) return pending;
    const task = this.saveDocument(path, options)
      .catch((error: unknown) => {
        showError(error);
        return false;
      })
      .finally(() => this.saves.delete(path));
    this.saves.set(path, task);
    return task;
  }

  private async saveDocument(
    path: string,
    {
      automatic,
      restore,
      encoding,
    }: { automatic?: boolean; restore?: boolean; encoding?: Encoding },
  ) {
    let doc = this.ready(path);
    if (
      !doc ||
      (!doc.dirty && !restore && !encoding && doc.external !== "modified")
    )
      return true;
    if (this.collab?.owns(path)) return this.saveShared(doc, automatic);
    if (automatic && doc.external) return false;
    if (!restore && doc.external === "modified")
      return this.conflict(doc, encoding);
    if (getSetting("editor.formatOnSave")) await this.format(doc);
    doc = this.ready(path);
    if (!doc) return false;
    try {
      await this.write(doc, encoding, false, restore);
      return true;
    } catch (error) {
      if (HostError.from(error).code !== "conflict") throw error;
      this.markConflict(path, error);
      if (automatic) return false;
      return this.conflict(doc, encoding);
    }
  }

  /** Co-edited documents are saved by the host from the shared text. */
  private async saveShared(doc: ReadyDocument, automatic?: boolean) {
    const collab = this.collab;
    if (!collab) return false;
    if (!collab.canEdit()) {
      if (!automatic)
        showError(
          new HostError(
            "permission_denied",
            "Saving needs the edit permission in this Codeshare session",
          ),
        );
      return false;
    }
    if (automatic && doc.external) return false;
    try {
      const saved = await collab.save(doc.path, doc.external === "modified");
      const current = this.ready(doc.path);
      if (current)
        this.publish({
          ...current,
          diskHash: saved.hash,
          dirty: false,
          external: null,
          savedVersionId: current.model.getAlternativeVersionId(),
        });
      return true;
    } catch (error) {
      if (HostError.from(error).code !== "conflict") throw error;
      const current = this.ready(doc.path);
      if (current) this.publish({ ...current, external: "modified" });
      if (automatic) return false;
      const action = await confirm({
        title: text("editor.dialog.conflict.title"),
        body: `${fileName(doc.path)} changed on disk while it was being edited together. Overwrite it with the shared text?`,
        actions: [
          { id: "overwrite", label: "Overwrite", variant: "primary" },
          CANCEL,
        ],
        cancelId: CANCEL.id,
      });
      if (action !== "overwrite") return false;
      const saved = await collab.save(doc.path, true);
      const latest = this.ready(doc.path);
      if (latest)
        this.publish({
          ...latest,
          diskHash: saved.hash,
          dirty: false,
          external: null,
        });
      return true;
    }
  }

  private markConflict(path: string, error: unknown) {
    const doc = this.ready(path);
    if (!doc) return;
    const details = objectState(HostError.from(error).details);
    if (typeof details.diskHash === "string")
      this.diskVersions.set(path, {
        hash: details.diskHash,
        mtimeMs: doc.mtimeMs,
      });
    this.publish({ ...doc, external: "modified" });
    this.scheduleAutoSave(path);
  }

  private async write(
    doc: ReadyDocument,
    encoding = doc as Encoding,
    force = false,
    restore = false,
  ) {
    const version = doc.model.getAlternativeVersionId();
    const result = await this.host.call("fs.writeFile", {
      path: doc.path,
      content: doc.model.getValue(),
      encoding: encoding.encoding,
      hasBom: encoding.hasBom,
      expectedHash: restore ? undefined : doc.diskHash,
      force,
    });
    const current = this.ready(doc.path);
    if (current?.model !== doc.model || !this.alive) return;
    const previousRead = this.readOptions.get(doc.path);
    if (previousRead?.encoding && encoding.encoding !== previousRead.encoding) {
      this.readOptions.set(doc.path, {
        ...previousRead,
        encoding: encoding.encoding,
      });
    }
    const dirty = doc.model.getAlternativeVersionId() !== version;
    this.diskVersions.delete(doc.path);
    this.publish({
      ...current,
      encoding: encoding.encoding,
      hasBom: encoding.hasBom,
      savedVersionId: version,
      diskHash: result.hash,
      mtimeMs: result.mtimeMs,
      dirty,
      external: null,
    });
    if (dirty) {
      this.recovery.changed(doc.path);
      this.scheduleAutoSave(doc.path);
    } else await this.recovery.forget(doc.path);
  }

  private async conflict(doc: ReadyDocument, encoding?: Encoding) {
    const action = await confirm({
      title: text("editor.dialog.conflict.title"),
      body: `${fileName(doc.path)} changed since it was opened. Choose how to handle the changes.`,
      actions: [
        { id: "compare", label: "Compare" },
        { id: "overwrite", label: "Overwrite", variant: "primary" },
        RELOAD,
        CANCEL,
      ],
      cancelId: CANCEL.id,
    });
    const current = this.ready(doc.path);
    if (!current) return false;
    if (action === "compare") await this.compare(doc.path);
    if (action === "reload") return this.reload(doc.path, undefined, true);
    if (action !== "overwrite") return false;
    if (getSetting("editor.formatOnSave")) await this.format(current);
    await this.write(this.ready(doc.path) ?? current, encoding, true);
    return true;
  }

  async reload(path: string, encoding?: string, confirmEvenIfClean = false) {
    const doc = this.ready(path);
    if (!doc) return false;
    if (doc.dirty || confirmEvenIfClean) {
      const action = await confirm({
        title: `Reload ${fileName(path)} from disk?`,
        body: "Unsaved changes will be discarded.",
        actions: [{ ...RELOAD, variant: "primary" }, CANCEL],
        cancelId: CANCEL.id,
      });
      if (action !== RELOAD.id) return false;
    }
    const options = {
      ...this.readOptions.get(path),
      ...(encoding ? { encoding } : {}),
    };
    try {
      const result = await this.host.call("fs.readFile", { path, ...options });
      if (!this.alive || this.ready(path)?.model !== doc.model) return false;
      this.replaceFromDisk(doc, result);
      this.readOptions.set(path, options);
      await this.recovery.forget(path);
      return true;
    } catch (error) {
      showError(error);
      return false;
    }
  }
}
