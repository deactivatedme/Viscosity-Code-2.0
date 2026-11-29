import type { editor } from "monaco-editor";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { ReadFileResult } from "../../protocol/generated/ReadFileResult";
import type { Workspace } from "../../protocol/generated/Workspace";
import {
  applyIndentation,
  createTextModel,
  editorStore,
  loadMonaco,
} from "./documents";
import type { Document, ReadyDocument } from "./documents";
import { fileName } from "./groups";
import type { Groups } from "./groups";
import { describeTab, workspaceFile } from "./tabs";
import { Recovery } from "./recovery";
import type { CollabHook } from "../codeshare/collabHook";

type ReadOptions = { maxBytes?: number; encoding?: string };
export const EDITOR_READ_LIMIT = 64 * 1024 * 1024;

export abstract class EditorDocuments {
  protected alive = true;
  protected docs = new Map<string, Document>();
  protected reads = new Map<string, Promise<void>>();
  protected readOptions = new Map<string, ReadOptions>();
  protected recovery: Recovery;
  /** Set while a Codeshare session shares this workspace. */
  protected collab: CollabHook | null = null;

  constructor(
    protected host: HostConnection,
    public workspace: Workspace,
    protected separator: "/" | "\\",
  ) {
    this.recovery = new Recovery(host, workspace.id, (path) =>
      this.ready(path),
    );
  }

  abstract get layout(): Groups;
  protected abstract disposeUnused(): void;
  protected abstract scheduleAutoSave(path: string): void;

  contains(path: string) {
    const root = this.workspace.rootPath;
    return (
      path !== root &&
      path.startsWith(
        root.endsWith(this.separator) ? root : root + this.separator,
      )
    );
  }

  ready(path: string): ReadyDocument | undefined {
    const doc = this.docs.get(path);
    return doc?.loadState === "ready" ? (doc as ReadyDocument) : undefined;
  }

  protected *readyDocuments() {
    for (const path of this.docs.keys()) {
      const doc = this.ready(path);
      if (doc) yield doc;
    }
  }

  protected publish(doc: Document) {
    if (!this.alive) return;
    this.docs.set(doc.path, doc);
    editorStore.setState({ documents: new Map(this.docs) });
  }

  protected ensureVisible() {
    for (const { activePath } of this.layout.groups) {
      if (!activePath) continue;
      const { path, kind, staged } = describeTab(activePath);
      if (
        workspaceFile({ kind, path }) &&
        kind !== "image" &&
        kind !== "settings" &&
        !(kind === "git-diff" && staged) &&
        !this.docs.has(path)
      )
        void this.load(path);
    }
  }

  load(
    path: string,
    options: ReadOptions = this.readOptions.get(path) ?? {},
  ): Promise<void> {
    const pending = this.reads.get(path);
    if (pending) return pending;
    this.publish({ path, loadState: "loading" });
    const request = this.host
      .call("fs.readFile", { path, ...options })
      .then(async (result) => {
        await this.createDocument(path, result);
        if (this.alive) this.readOptions.set(path, options);
      })
      .catch((error: unknown) => {
        this.publish({ path, loadState: { error: HostError.from(error) } });
      })
      .finally(() => {
        this.reads.delete(path);
        if (
          this.alive &&
          !this.layout.groups.some(({ tabs }) =>
            tabs.some((tab) => describeTab(tab).path === path),
          )
        )
          this.disposeUnused();
      });
    this.reads.set(path, request);
    return request;
  }

  protected async createDocument(path: string, result?: ReadFileResult) {
    const monaco = await loadMonaco();
    if (!this.alive) return;
    const match = languageForPath(monaco, path);
    const model = createTextModel(
      monaco,
      result?.content ?? "",
      match?.id ?? "plaintext",
      monaco.Uri.file(path),
    );
    const eol = this.fileEol(result, model);
    model.setEOL(
      eol === "crlf"
        ? monaco.editor.EndOfLineSequence.CRLF
        : monaco.editor.EndOfLineSequence.LF,
    );
    applyIndentation(model);
    const doc: ReadyDocument = {
      path,
      model,
      loadState: "ready",
      languageId: model.getLanguageId(),
      languageName: match?.aliases?.[0] ?? "Plain Text",
      encoding: result?.encoding ?? "utf-8",
      hasBom: result?.hasBom ?? false,
      eol,
      diskHash: result?.hash ?? null,
      mtimeMs: result?.mtimeMs ?? 0,
      savedVersionId: result ? model.getAlternativeVersionId() : -1,
      dirty: !result,
      external: result ? null : "deleted",
    };
    this.publish(doc);
    model.onDidChangeContent(() => this.edited(path));
    if (result && this.contains(path)) this.collab?.attach(doc);
    return doc;
  }

  protected fileEol(
    result: ReadFileResult | undefined,
    model: editor.ITextModel,
  ): "lf" | "crlf" {
    return result?.lineEnding === "crlf" ||
      (result?.lineEnding === "mixed" && model.getEOL() === "\r\n")
      ? "crlf"
      : "lf";
  }

  protected edited(path: string) {
    const doc = this.ready(path);
    if (!doc) return;
    const dirty = this.collab?.owns(path)
      ? (this.collab.dirty(path) ?? doc.dirty)
      : doc.model.getAlternativeVersionId() !== doc.savedVersionId;
    const eol = doc.model.getEOL() === "\r\n" ? "crlf" : "lf";
    if (dirty !== doc.dirty || eol !== doc.eol)
      this.publish({ ...doc, dirty, eol });
    if (dirty) this.recovery.changed(path);
    else if (doc.dirty) void this.recovery.forget(path);
    this.scheduleAutoSave(path);
  }

  openAnyway(path: string, size: number) {
    if (size <= EDITOR_READ_LIMIT)
      void this.load(path, { ...this.readOptions.get(path), maxBytes: size });
  }
}

export function languageForPath(
  monaco: typeof import("monaco-editor"),
  path: string,
) {
  const suffix = fileName(path).toLowerCase();
  const available = monaco.languages.getLanguages();
  return (
    available.find((lang) =>
      lang.filenames?.some((name) => name.toLowerCase() === suffix),
    ) ??
    available
      .flatMap((lang) =>
        (lang.extensions ?? []).map((extension) => ({ lang, extension })),
      )
      .filter(({ extension }) => suffix.endsWith(extension.toLowerCase()))
      .sort((a, b) => b.extension.length - a.extension.length)[0]?.lang
  );
}
