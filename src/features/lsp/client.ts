import type {
  LspWorkspaceEdit as WorkspaceEdit,
  LspRenameLocation,
  LspLocation,
  LspSymbol,
  LspTextEdit,
} from "../../protocol/lspResults";
import type {
  IDisposable,
  IPosition,
  IRange,
  Uri,
  editor,
} from "monaco-editor";
import type { LspDiagnostics } from "../../protocol/generated/LspDiagnostics";
import type { LspPosition } from "../../protocol/generated/LspPosition";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import { SingleFlight } from "../../host/singleFlight";
import type { LspDocument } from "../../protocol/generated/LspDocument";
import { HostError } from "../../host/connection";
import { pick } from "../../design/primitives/QuickPick";
import { registerCommand } from "../../shell/commands";
import { showError, showToast } from "../../shell/toasts";
import {
  editorStore,
  loadMonaco,
  type ReadyDocument,
} from "../editor/documents";
import type { EditorSession } from "../editor/EditorSession";
import { settingsStore, getSetting } from "../settings/settingsStore";
import { position, range } from "./positions";
import { registerProviders } from "./providers";
import { applyRename } from "./rename";
import { appendOutput, lspStore, showOutput, type SymbolEntry } from "./store";

type Monaco = Awaited<ReturnType<typeof loadMonaco>>;
type Feature =
  | "completion"
  | "resolveCompletion"
  | "hover"
  | "signatureHelp"
  | "definition"
  | "references"
  | "documentSymbols"
  | "prepareRename"
  | "rename"
  | "format";
type Sync = {
  action: "open" | "change" | "save" | "close";
  params: LspDocument;
};
type Document = {
  doc: ReadyDocument;
  dispose: IDisposable;
  version: number;
  hash: string | null;
};

export class LanguageClient {
  private documents = new Map<editor.ITextModel, Document>();
  private queues = new Map<string, SingleFlight<Sync>>();
  private registrations = new Map<string, IDisposable[]>();
  private disabledWorkers = new Map<string, () => void>();
  private disposables: (() => void)[] = [];
  private monaco?: Monaco;
  private live = true;
  private statusRequest = 0;
  private reload: Promise<unknown> = Promise.resolve();
  private settings = this.configuration();
  private markOwners = new Map<editor.ITextModel, string>();
  private activeSymbolGeneration = 0;

  constructor(readonly session: EditorSession) {
    const {
      connection: host,
      workspace: { id },
    } = session;
    this.disposables.push(
      host.on("lsp.statusChanged", (event) => {
        if (event.workspaceId === id) void this.refresh().catch(showError);
      }),
      host.on("lsp.log", (event) => {
        if (event.workspaceId === id)
          appendOutput(event.server, event.message + "\n");
      }),
      host.on("lsp.diagnostics", (event) => {
        if (event.workspaceId === id) this.diagnostics(event);
      }),
      editorStore.subscribe(() => this.sync()),
      settingsStore.subscribe(() => {
        const settings = this.configuration();
        if (this.settings === settings) return;
        this.settings = settings;
        this.reload = this.reload
          .then(async () => {
            await Promise.allSettled(
              [...this.queues.values()].map((queue) => queue.drained()),
            );
            await host.call("lsp.stop", { workspaceId: id });
            if (!this.live) return;
            lspStore.setState({ diagnostics: {}, symbols: {} });
            await this.refresh();
            for (const document of this.documents.values())
              this.enqueue("open", document);
          })
          .catch(showError);
      }),
      registerCommand({
        id: "lsp.restart",
        title: "Restart Server",
        category: "Language Server",
        when: () =>
          !!this.currentServer() &&
          !["disabled", "not_installed"].includes(
            this.currentServer()?.state ?? "",
          ),
        run: () => {
          const language = session.activeDocument?.languageId;
          if (language)
            return host
              .call("lsp.restart", { workspaceId: id, language })
              .then(() => {});
        },
      }),
      registerCommand({
        id: "lsp.showOutput",
        title: "Show Output",
        category: "Language Server",
        when: () => !!this.currentServer(),
        run: () => showOutput(this.currentServer()?.command ?? "Tasks"),
      }),
      registerCommand({
        id: "editor.gotoSymbol",
        title: "Go to Symbol in Editor",
        category: "Editor",
        when: () => !!session.activeDocument && !!this.currentServer(),
        async run() {
          const doc = session.activeDocument;
          if (!doc) return;
          const items = flatten(
            (await session.languageClient?.symbols(doc.model)) ?? [],
          );
          const selected = await pick({
            placeholder: "Go to Symbol",
            items: items.map((symbol, index) => ({
              id: String(index),
              label: symbol.name,
              value: symbol.selectionRange,
            })),
          });
          if (selected)
            session.revealMatch(
              doc.path,
              selected.start.line + 1,
              selected.start.character + 1,
              selected.end.character + 1,
              true,
            );
        },
      }),
    );
    void loadMonaco()
      .then((monaco) => {
        if (!this.live) return;
        this.monaco = monaco;
        const markers = monaco.editor.onDidChangeMarkers((uris) =>
          this.builtinMarkers(uris),
        );
        const opener = monaco.editor.registerEditorOpener({
          openCodeEditor: async (source, target, selection) => {
            if (
              !this.documents.has(source.getModel()!) ||
              target.scheme !== "file"
            )
              return false;
            await this.openTarget(target, selection);
            return true;
          },
        });
        this.disposables.push(
          () => markers.dispose(),
          () => opener.dispose(),
        );
        this.sync();
        this.applyProviders();
      })
      .catch(showError);
    void this.refresh().catch(showError);
  }

  private configuration() {
    return JSON.stringify([
      getSetting("lsp.enabled"),
      getSetting("lsp.servers"),
    ]);
  }

  private path(uri: Uri) {
    const path = uri.fsPath;
    return this.session.pathSeparator === "\\"
      ? path.replaceAll("/", "\\")
      : path;
  }

  private async openTarget(target: Uri, selection?: IRange | IPosition) {
    if (target.scheme !== "file") return;
    const path = this.path(target);
    if (!this.session.contains(path)) {
      try {
        await this.session.connection.call("fs.stat", { path });
        this.session.openLanguageLocation(path, selection);
      } catch {
        showToast(path);
      }
      return;
    }
    const line =
      selection &&
      ("lineNumber" in selection
        ? selection.lineNumber
        : selection.startLineNumber);
    const column =
      selection &&
      ("column" in selection ? selection.column : selection.startColumn);
    this.session.revealMatch(path, line ?? 1, column ?? 1, column ?? 1, true);
  }

  async goToDefinition(model: editor.ITextModel, cursor: IPosition) {
    const result = await this.request<LspLocation | LspLocation[]>(
      "definition",
      model,
      position(cursor),
    );
    if (!this.live || !this.monaco) return;
    const candidates = Array.isArray(result) ? result : result ? [result] : [];
    const targets = candidates.map((item) => ({
      uri: this.monaco!.Uri.parse("uri" in item ? item.uri : item.targetUri),
      range: range("range" in item ? item.range : item.targetSelectionRange),
    }));
    const target =
      targets.find(({ uri }) => uri.toString() !== model.uri.toString()) ??
      targets[0];
    if (!target) {
      showToast("No definition found");
      return;
    }
    await this.openTarget(target.uri, target.range);
  }

  private sync() {
    if (!this.live || !this.monaco) return;
    const next = new Set<editor.ITextModel>();
    for (const doc of editorStore.getState().documents.values()) {
      if (doc.loadState !== "ready" || !this.session.contains(doc.path))
        continue;
      next.add(doc.model);
      const current = this.documents.get(doc.model);
      if (
        current &&
        current.doc.path === doc.path &&
        current.doc.languageId === doc.languageId
      ) {
        const saved =
          current.hash !== doc.diskHash &&
          doc.diskHash !== null &&
          !doc.dirty &&
          !doc.external;
        current.doc = doc;
        current.hash = doc.diskHash;
        if (saved) this.enqueue("save", current);
        continue;
      }
      if (current) {
        current.dispose.dispose();
        this.enqueue("close", current);
      }
      const document = {
        doc,
        hash: doc.diskHash,
        version: doc.model.getVersionId(),
        dispose: doc.model.onDidChangeContent(() => {
          const current = this.documents.get(doc.model);
          if (!current) return;
          current.version = doc.model.getVersionId();
          this.enqueue("change", current);
        }),
      };
      this.documents.set(doc.model, document);
      this.enqueue("open", document);
    }
    for (const [model, document] of this.documents) {
      if (!next.has(model)) {
        document.dispose.dispose();
        this.enqueue("close", document);
        this.documents.delete(model);
        this.markOwners.delete(model);
        const path = document.doc.path;
        lspStore.setState(({ diagnostics, markers, symbols }) => {
          const remove = <T>(map: Record<string, T>) =>
            Object.fromEntries(
              Object.entries(map).filter(([key]) => key !== path),
            );
          return {
            diagnostics: remove(diagnostics),
            markers: remove(markers),
            symbols: remove(symbols),
          };
        });
      }
    }
  }

  private enqueue(
    action: "open" | "change" | "save" | "close",
    document: Document,
  ) {
    const { path, languageId, model } = document.doc;
    const params = {
      workspaceId: this.session.workspace.id,
      path,
      languageId,
      version: document.version,
      ...(action === "close" || model.isDisposed()
        ? {}
        : { text: model.getValue() }),
    };
    let queue = this.queues.get(path);
    if (!queue) {
      queue = new SingleFlight(
        ({ action, params }: Sync) =>
          this.session.connection.call(`lsp.${action}`, params),
        (previous, next) =>
          previous.action === "change" && next.action === "change"
            ? next
            : undefined,
        (error) => {
          if (this.live) showError(error);
        },
      );
      this.queues.set(path, queue);
    }
    const task = queue.push({ action, params });
    if (action === "close") {
      const current = queue;
      void task.then(() => {
        if (
          this.queues.get(path) === current &&
          current.idle &&
          ![...this.documents.values()].some(({ doc }) => doc.path === path)
        )
          this.queues.delete(path);
      });
    }
  }

  private async refresh() {
    const ordinal = ++this.statusRequest;
    const { servers } = await this.session.connection.call("lsp.status", {
      workspaceId: this.session.workspace.id,
    });
    if (!this.live || ordinal !== this.statusRequest) return;
    lspStore.setState({
      servers,
      output: {
        ...Object.fromEntries(
          servers
            .filter(({ pid, state }) => pid || state === "crashed")
            .map(({ command }) => [command, ""]),
        ),
        ...lspStore.getState().output,
      },
    });
    this.applyProviders();
  }

  currentServer() {
    const current = this.session.activeDocument;
    return lspStore
      .getState()
      .servers.find(
        ({ languages }) => current && languages.includes(current.languageId),
      );
  }

  private applyProviders() {
    const monaco = this.monaco;
    if (!monaco) return;
    const desired = new Set(
      lspStore
        .getState()
        .servers.filter(({ state }) => state === "ready")
        .flatMap(({ languages }) => languages),
    );
    for (const [language, entries] of this.registrations) {
      if (desired.has(language)) continue;
      entries.forEach((item) => item.dispose());
      this.registrations.delete(language);
      this.disabledWorkers.get(language)?.();
      this.disabledWorkers.delete(language);
    }
    for (const language of desired) {
      if (this.registrations.has(language)) continue;
      const defaults =
        language === "typescript"
          ? monaco.typescript.typescriptDefaults
          : language === "javascript"
            ? monaco.typescript.javascriptDefaults
            : undefined;
      if (defaults) {
        const previous = defaults.modeConfiguration;
        const diagnostics = defaults.getDiagnosticsOptions();
        defaults.setDiagnosticsOptions({
          ...diagnostics,
          noSemanticValidation: true,
          noSyntaxValidation: true,
          noSuggestionDiagnostics: true,
        });
        defaults.setModeConfiguration({
          ...previous,
          diagnostics: false,
          completionItems: false,
          hovers: false,
          documentSymbols: false,
          documentRangeFormattingEdits: false,
          definitions: false,
          references: false,
          rename: false,
          signatureHelp: false,
        });
        this.disabledWorkers.set(language, () => {
          defaults.setModeConfiguration(previous);
          defaults.setDiagnosticsOptions(diagnostics);
        });
      }
      this.registrations.set(
        language,
        registerProviders(monaco, this, language),
      );
    }
    this.builtinMarkers([...this.documents.keys()].map((model) => model.uri));
  }

  async request<T>(
    method: Feature,
    model: editor.ITextModel,
    cursor?: LspPosition,
    params?: JsonValue,
  ): Promise<T | null> {
    const document = this.documents.get(model);
    if (!document || !this.registrations.has(document.doc.languageId))
      return null;
    try {
      await this.queues.get(document.doc.path)?.drained();
      return (await this.session.connection.call(`lsp.${method}` as const, {
        workspaceId: this.session.workspace.id,
        path: document.doc.path,
        position: cursor,
        params,
      })) as unknown as T | null;
    } catch (error) {
      if (
        ["cancelled", "unavailable", "method_not_found"].includes(
          HostError.from(error).code,
        )
      )
        return null;
      throw error;
    }
  }

  async symbols(model: editor.ITextModel) {
    const path = this.documents.get(model)?.doc.path;
    if (!path) return [];
    const result = await this.request<LspSymbol[]>("documentSymbols", model);
    const normalize = (items: LspSymbol[]): SymbolEntry[] =>
      items.flatMap((item) => {
        const range = item.range ?? item.location?.range;
        return range
          ? [
              {
                name: item.name,
                kind: item.kind,
                range,
                selectionRange: item.selectionRange ?? range,
                children: normalize(item.children ?? []),
              },
            ]
          : [];
      });
    const items = normalize(result ?? []);
    if (this.live)
      lspStore.setState(({ symbols }) => ({
        symbols: { ...symbols, [path]: items },
      }));
    return items;
  }

  updateOutline(model: editor.ITextModel) {
    const id = ++this.activeSymbolGeneration;
    window.setTimeout(() => {
      if (
        this.live &&
        id === this.activeSymbolGeneration &&
        !model.isDisposed()
      )
        void this.symbols(model).catch(showError);
    }, 300);
  }

  async prepareRename(model: editor.ITextModel, cursor: LspPosition) {
    const result = await this.request<LspRenameLocation>(
      "prepareRename",
      model,
      cursor,
    );
    return result && "placeholder" in result ? result.placeholder : undefined;
  }

  async rename(model: editor.ITextModel, cursor: LspPosition, name: string) {
    const edit = await this.request<WorkspaceEdit>("rename", model, cursor, {
      newName: name,
    });
    if (edit && this.monaco)
      await applyRename(this.session, edit, (uri) =>
        this.path(this.monaco!.Uri.parse(uri)),
      );
  }

  supports(model: editor.ITextModel) {
    return this.registrations.has(model.getLanguageId());
  }

  async format(model: editor.ITextModel) {
    const version = model.getVersionId();
    const { tabSize, insertSpaces } = model.getOptions();
    const edits = await this.request<LspTextEdit[]>(
      "format",
      model,
      undefined,
      {
        options: { tabSize, insertSpaces },
      },
    );
    if (!edits?.length || model.isDisposed()) return;
    if (model.getVersionId() !== version)
      throw new Error(
        "The document changed while the language server was formatting it.",
      );
    model.pushStackElement();
    model.pushEditOperations(
      [],
      edits.map(({ range: extent, newText }) => ({
        range: range(extent),
        text: newText,
      })),
      () => null,
    );
    model.pushStackElement();
  }

  private diagnostics(event: LspDiagnostics) {
    const path = event.path;
    const document = [...this.documents.values()].find(
      (entry) => entry.doc.path === path,
    );
    if (event.version !== null && document && event.version < document.version)
      return;
    const monaco = this.monaco;
    if (monaco && document && !document.doc.model.isDisposed()) {
      const { model, languageId } = document.doc;
      const server = lspStore
        .getState()
        .servers.find(({ languages }) => languages.includes(languageId));
      const owner = server?.name ?? server?.command ?? "Language Server";
      const previous = this.markOwners.get(model);
      if (previous && previous !== owner)
        monaco.editor.setModelMarkers(model, previous, []);
      this.markOwners.set(model, owner);
      monaco.editor.setModelMarkers(
        model,
        owner,
        event.diagnostics.map((diagnostic) => ({
          ...range(diagnostic.range),
          message: diagnostic.message,
          severity:
            [
              monaco.MarkerSeverity.Error,
              monaco.MarkerSeverity.Warning,
              monaco.MarkerSeverity.Info,
              monaco.MarkerSeverity.Hint,
            ][(diagnostic.severity ?? 1) - 1] ?? monaco.MarkerSeverity.Info,
          source: diagnostic.source ?? owner,
          code: diagnostic.code == null ? undefined : String(diagnostic.code),
        })),
      );
    }
    lspStore.setState(({ diagnostics }) => ({
      diagnostics: {
        ...diagnostics,
        [path]: event.diagnostics.map((item) => ({ ...item, path })),
      },
    }));
  }

  private builtinMarkers(uris: readonly Uri[]) {
    const monaco = this.monaco;
    if (!monaco) return;
    const updates: Record<string, import("./store").Problem[]> = {};
    for (const uri of uris) {
      const model = monaco.editor.getModel(uri);
      const document = model && this.documents.get(model);
      if (!model || !document) continue;
      const { path, languageId } = document.doc;
      updates[path] = this.registrations.has(languageId)
        ? []
        : monaco.editor
            .getModelMarkers({ resource: uri })
            .filter(({ owner }) => owner !== this.markOwners.get(model))
            .map((marker) => ({
              path,
              message: marker.message,
              source: marker.source ?? marker.owner,
              code:
                typeof marker.code === "string"
                  ? marker.code
                  : (marker.code?.value ?? null),
              severity:
                marker.severity === monaco.MarkerSeverity.Error
                  ? 1
                  : marker.severity === monaco.MarkerSeverity.Warning
                    ? 2
                    : marker.severity === monaco.MarkerSeverity.Info
                      ? 3
                      : 4,
              range: {
                start: position({
                  lineNumber: marker.startLineNumber,
                  column: marker.startColumn,
                }),
                end: position({
                  lineNumber: marker.endLineNumber,
                  column: marker.endColumn,
                }),
              },
            }));
    }
    if (Object.keys(updates).length)
      lspStore.setState(({ markers }) => ({
        markers: { ...markers, ...updates },
      }));
  }

  dispose() {
    this.live = false;
    this.disposables.forEach((stop) => stop());
    for (const document of this.documents.values()) {
      document.dispose.dispose();
      this.enqueue("close", document);
    }
    void Promise.allSettled(
      [...this.queues.values()].map((queue) => queue.drained()),
    )
      .then(() =>
        this.session.connection.call("lsp.stop", {
          workspaceId: this.session.workspace.id,
        }),
      )
      .catch(showError);
    this.registrations.forEach((items) =>
      items.forEach((item) => item.dispose()),
    );
    this.disabledWorkers.forEach((restore) => restore());
    lspStore.setState({
      servers: [],
      diagnostics: {},
      markers: {},
      symbols: {},
      panel: null,
      channel: "Tasks",
      output: { Tasks: "" },
    });
  }
}

export function flatten(items: SymbolEntry[]): SymbolEntry[] {
  return items.flatMap((item) => [item, ...flatten(item.children ?? [])]);
}
