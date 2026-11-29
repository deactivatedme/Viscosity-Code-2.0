import type { editor } from "monaco-editor";
import { HostError } from "../../host/connection";
import type { FsChange } from "../../protocol/generated/FsChange";
import type { ReadFileResult } from "../../protocol/generated/ReadFileResult";
import { showError } from "../../shell/toasts";
import { createTextModel, loadMonaco } from "./documents";
import type { ReadyDocument } from "./documents";
import { EditorSaves } from "./EditorSaves";
import { DIFF_PREFIX } from "./groups";

interface Diff {
  path: string;
  original: editor.ITextModel;
}

export abstract class EditorDisk extends EditorSaves {
  private changes = new Map<string, symbol>();
  protected diffs = new Map<string, Diff>();
  protected abstract views: Map<string, editor.IStandaloneCodeEditor>;
  abstract open(path: string): void;

  protected replaceFromDisk(doc: ReadyDocument, result: ReadFileResult) {
    const views = [...this.views.values()].filter(
      (view) => view.getModel() === doc.model,
    );
    const states = views.map((view) => view.saveViewState());
    doc.model.setValue(result.content);
    const eol = this.fileEol(result, doc.model);
    doc.model.setEOL(eol === "crlf" ? 1 : 0);
    views.forEach((view, index) => view.restoreViewState(states[index]));
    this.diskVersions.delete(doc.path);
    this.publish({
      ...doc,
      diskHash: result.hash,
      mtimeMs: result.mtimeMs,
      encoding: result.encoding,
      hasBom: result.hasBom,
      eol,
      savedVersionId: doc.model.getAlternativeVersionId(),
      dirty: false,
      external: null,
    });
    this.scheduleAutoSave(doc.path);
  }

  async diskChanged(changes: FsChange[]) {
    const possible = new Set(changes.map((change) => change.path));
    await Promise.all(
      [...this.readyDocuments()]
        .filter((doc) =>
          [...possible].some(
            (path) =>
              doc.path === path || doc.path.startsWith(path + this.separator),
          ),
        )
        .map((doc) => this.checkDisk(doc.path)),
    );
  }

  private async checkDisk(path: string) {
    // The host applies disk changes to co-edited documents itself.
    if (this.collab?.owns(path)) return;
    const version = Symbol(path);
    this.changes.set(path, version);
    const current = () =>
      this.alive && this.changes.get(path) === version
        ? this.ready(path)
        : undefined;
    try {
      await this.saves.get(path);
      if (!current()) return;
      const result = await this.host.call("fs.readFile", {
        path,
        ...this.readOptions.get(path),
      });
      const doc = current();
      if (!doc) return;
      if (result.hash === doc.diskHash) {
        if (doc.external)
          this.publish({ ...doc, external: null, mtimeMs: result.mtimeMs });
        return;
      }
      if (doc.dirty) {
        this.diskVersions.set(path, {
          hash: result.hash,
          mtimeMs: result.mtimeMs,
        });
        this.publish({ ...doc, external: "modified" });
        this.scheduleAutoSave(path);
      } else {
        this.replaceFromDisk(doc, result);
        void this.recovery.forget(path);
      }
    } catch (error) {
      const doc = current();
      if (!doc) return;
      if (HostError.from(error).code === "not_found") {
        this.diskVersions.delete(path);
        this.publish({ ...doc, external: "deleted" });
        this.scheduleAutoSave(path);
      } else showError(error);
    } finally {
      if (this.changes.get(path) === version) this.changes.delete(path);
    }
  }

  keepMine(path: string) {
    const doc = this.ready(path);
    const disk = this.diskVersions.get(path);
    if (doc && disk) {
      this.diskVersions.delete(path);
      this.publish({
        ...doc,
        diskHash: disk.hash,
        mtimeMs: disk.mtimeMs,
        external: null,
      });
      if (doc.dirty) this.recovery.changed(path);
      this.scheduleAutoSave(path);
    }
  }

  getDiff(path: string) {
    return this.diffs.get(path);
  }

  async compare(path: string) {
    try {
      const doc = this.ready(path);
      if (!doc) return;
      const disk = await this.host.call("fs.readFile", {
        path,
        ...this.readOptions.get(path),
      });
      const monaco = await loadMonaco();
      const diffPath = DIFF_PREFIX + path;
      if (!this.alive || this.ready(path)?.model !== doc.model) return;
      const existing = this.diffs.get(diffPath);
      if (existing) existing.original.setValue(disk.content);
      else
        this.diffs.set(diffPath, {
          path,
          original: createTextModel(monaco, disk.content, doc.languageId),
        });
      this.open(diffPath);
    } catch (error) {
      showError(error);
    }
  }
}
