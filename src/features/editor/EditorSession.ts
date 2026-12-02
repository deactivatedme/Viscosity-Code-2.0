import { disposeTextModel } from "./diffModels";
import { settingsNavigation } from "../settings/navigation";
import type { ContextItem } from "../../protocol/generated/ContextItem";
import { text } from "../voice/strings";
import type { LanguageClient } from "../lsp/client";
import type { WriteFileResult } from "../../protocol/generated/WriteFileResult";
import type { IPosition, IRange, editor } from "monaco-editor";
import { confirm } from "../../design/primitives/Dialog";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { Workspace } from "../../protocol/generated/Workspace";
import { showError, showToast } from "../../shell/toasts";
import { effectiveSetting, settingsStore } from "../settings/settingsStore";
import { rememberFile } from "../search/openHistory";
import { workspaceStore } from "../workspace/workspaceStore";
import {
  flushWorkspaceState,
  objectState,
  updateWorkspaceState,
} from "../workspace/workspaceState";
import {
  applyIndentation,
  editorStore,
  indentationOptions,
  loadMonaco,
} from "./documents";
import {
  activeGroup,
  DIFF_PREFIX,
  fileName,
  removeTab,
  restoreGroups,
  selectTab,
  serializeGroups,
  splitRight,
} from "./groups";
import type { Groups } from "./groups";
import { remapPath } from "./remapPath";
import { retargetModel } from "./modelRetarget";
import { languageForPath } from "./EditorDocuments";
import { EditorDisk } from "./EditorDisk";
import {
  describeTab,
  editableTab,
  refDiffKey,
  workspaceFile,
  imageMime,
  SETTINGS_TAB,
  tabKey,
} from "./tabs";
import type { RefDiff } from "./tabs";
import { CANCEL } from "./EditorSaves";
import type { CollabHook, CollabPatch } from "../codeshare/collabHook";

type View = editor.IStandaloneCodeEditor;
type SavedView = editor.ICodeEditorViewState | null;

export class EditorSession extends EditorDisk {
  languageClient?: LanguageClient;
  indexAvailable = false;
  private externalPositions = new Map<string, number>();

  get pathSeparator() {
    return this.separator;
  }

  openLanguageLocation(path: string, selection?: IRange | IPosition) {
    const line =
      selection &&
      ("lineNumber" in selection
        ? selection.lineNumber
        : selection.startLineNumber);
    this.externalPositions.set(path, line ?? 1);
    this.select(tabKey("external-file", path));
  }

  languageLocation(path: string) {
    return this.externalPositions.get(path) ?? 1;
  }

  acceptLanguageEdit(path: string, content: string, disk: WriteFileResult) {
    const doc = this.ready(path);
    if (!doc || doc.model.isDisposed()) return;
    doc.model.pushStackElement();
    doc.model.pushEditOperations(
      [],
      [{ range: doc.model.getFullModelRange(), text: content }],
      () => null,
    );
    doc.model.pushStackElement();
    this.diskVersions.delete(path);
    this.publish({
      ...doc,
      dirty: false,
      external: null,
      mtimeMs: disk.mtimeMs,
      diskHash: disk.hash,
      savedVersionId: doc.model.getAlternativeVersionId(),
    });
    void this.recovery.forget(path).catch(showError);
  }

  protected views = new Map<string, View>();
  private viewStates = new Map<string, Map<string, SavedView>>();
  private revealPending = new Map<
    string,
    { path: string; line: number; start: number; end: number; focus: boolean }
  >();
  private focusNext: string | null = null;
  private runningClose = false;
  private disposeSettings: () => void;

  constructor(
    host: HostConnection,
    workspace: Workspace,
    separator: "/" | "\\",
  ) {
    super(host, workspace, separator);
    const saved = objectState(objectState(workspace.state).editor).groups;
    const layout = restoreGroups(saved, (path) => this.contains(path));
    editorStore.setState({
      layout,
      documents: new Map(),
      images: new Map(),
      status: null,
    });
    const firstTab = activeGroup(layout).activePath;
    workspaceStore.setState({
      selectedPath:
        firstTab && workspaceFile(describeTab(firstTab))
          ? describeTab(firstTab).path || null
          : null,
    });
    this.disposeSettings = settingsStore.subscribe((state, previous) => {
      if (state === previous) return;
      const oldIndent = this.indent;
      const current = indentationOptions();
      if (
        Object.keys(current).some(
          (key) =>
            current[key as keyof typeof current] !==
            oldIndent[key as keyof typeof oldIndent],
        )
      ) {
        this.indent = current;
        for (const doc of this.readyDocuments()) applyIndentation(doc.model);
      }
      if (
        effectiveSetting(state, "files.autoSave") !==
          effectiveSetting(previous, "files.autoSave") ||
        effectiveSetting(state, "files.autoSaveDelay") !==
          effectiveSetting(previous, "files.autoSaveDelay")
      ) {
        for (const doc of this.readyDocuments())
          this.scheduleAutoSave(doc.path);
      }
    });
    window.addEventListener("pagehide", this.flush);
    document.addEventListener("visibilitychange", this.onVisibility);
    this.ensureVisible();
    void this.restoreRecovery().catch(showError);
  }

  private indent = indentationOptions();
  get layout() {
    return editorStore.getState().layout;
  }
  get activePath() {
    return activeGroup(this.layout).activePath;
  }
  get activeDocument() {
    const tab = this.activePath ? describeTab(this.activePath) : undefined;
    return tab && editableTab(tab) ? this.ready(tab.path) : undefined;
  }

  update(layout: Groups, focus = true) {
    if (!this.alive || layout === this.layout) return;
    const previous = this.activePath;
    if (focus) this.focusNext = layout.activeGroupId;
    editorStore.setState({
      layout,
      ...(previous === activeGroup(layout).activePath ? {} : { status: null }),
    });
    updateWorkspaceState(this.host, this.workspace, "editor", {
      groups: serializeGroups(layout),
    });
    const path = activeGroup(layout).activePath;
    workspaceStore.setState({
      selectedPath:
        path && workspaceFile(describeTab(path))
          ? describeTab(path).path || null
          : null,
    });
    this.ensureVisible();
    if (previous && previous !== this.activePath)
      this.focusLost(describeTab(previous).path);
    if (focus)
      queueMicrotask(() => {
        const view = this.views.get(layout.activeGroupId);
        const active = activeGroup(layout).activePath;
        if (
          this.focusNext === layout.activeGroupId &&
          active &&
          view &&
          this.ready(describeTab(active).path)?.model === view.getModel()
        ) {
          this.focusNext = null;
          view.focus();
        }
      });
  }

  focusGroup(id: string) {
    if (!this.layout.groups.some((group) => group.id === id)) return;
    if (this.layout.activeGroupId === id) this.views.get(id)?.focus();
    else this.update({ ...this.layout, activeGroupId: id });
  }

  get connection() {
    return this.host;
  }

  open(path: string, group = this.layout.activeGroupId) {
    this.select(
      path.startsWith(DIFF_PREFIX)
        ? path
        : tabKey(imageMime(path) ? "image" : "text", path),
      group,
    );
  }

  openGitDiff(path: string, staged: boolean) {
    this.select(tabKey("git-diff", path, staged));
  }

  openUtility(
    kind:
      | "theme-studio"
      | "stats-card"
      | "health"
      | "workflows"
      | "devin"
      | "architecture-map"
      | "project-memory",
  ) {
    const key = tabKey(kind, "");
    const group = this.layout.groups.find((item) => item.tabs.includes(key));
    this.select(key, group?.id ?? this.layout.activeGroupId);
  }

  openDashboard() {
    const key = tabKey("dashboard", "");
    this.select(
      key,
      this.layout.groups.find((group) => group.tabs.includes(key))?.id ??
        this.layout.activeGroupId,
    );
  }

  openAudit() {
    const key = tabKey("audit", "");
    this.select(
      key,
      this.layout.groups.find((group) => group.tabs.includes(key))?.id ??
        this.layout.activeGroupId,
    );
  }

  /** Commit history of the repository, or of one repository-relative file. */
  openGitHistory(path = "") {
    this.select(tabKey("git-history", path));
  }

  openTimeline() {
    const key = tabKey("timeline", "");
    this.select(
      key,
      this.layout.groups.find((group) => group.tabs.includes(key))?.id ??
        this.layout.activeGroupId,
    );
  }

  openArena(id?: string) {
    this.select(id ? tabKey("arena", id) : tabKey("arena-new", ""));
  }

  openArenaScoreboard() {
    this.select(tabKey("arena-scoreboard", ""));
  }

  openCheckpoint(id: string) {
    this.select(tabKey("checkpoint-diff", id));
  }

  openServer(id: string) {
    const key = tabKey("server", id);
    const group = this.layout.groups.find((item) => item.tabs.includes(key));
    this.select(key, group?.id ?? this.layout.activeGroupId);
  }

  openStack() {
    const key = tabKey("stack", "");
    const group = this.layout.groups.find((item) => item.tabs.includes(key));
    this.select(key, group?.id ?? this.layout.activeGroupId);
  }

  openMission(id?: string) {
    const key = id ? tabKey("mission", id) : tabKey("mission-new", "");
    const active = this.layout.groups.find((group) => group.tabs.includes(key));
    this.select(key, active?.id ?? this.layout.activeGroupId);
  }

  closeMission(id: string) {
    this.closeMissionTab(tabKey("mission", id));
  }
  closeNewMission() {
    this.closeMissionTab(tabKey("mission-new", ""));
  }
  private closeMissionTab(key: string) {
    let next = this.layout;
    for (const group of next.groups)
      next = removeTab(next, group.id, key, false);
    this.update(next, false);
  }
  openRefDiff(ref: RefDiff) {
    this.select(refDiffKey(ref));
  }

  select(key: string, group = this.layout.activeGroupId) {
    const { kind, path } = describeTab(key);
    if (
      workspaceFile({ kind, path }) &&
      (kind === "diff" ? !this.diffs.has(key) : !this.contains(path))
    )
      return;
    if (kind === "text" || kind === "image")
      rememberFile(this.workspace.id, path);
    this.update(selectTab(this.layout, group, key));
  }

  openEnvironmentSettings() {
    settingsNavigation.setState(({ open }) => ({ open: open + 1 }));
    this.openSettings();
  }

  openSettings() {
    const existing = this.layout.groups.find(({ tabs }) =>
      tabs.includes(SETTINGS_TAB),
    );
    this.select(SETTINGS_TAB, existing?.id ?? this.layout.activeGroupId);
  }

  agentContext(
    selection: boolean,
  ): Exclude<ContextItem, { kind: "projectMemory" }> | undefined {
    const active = this.activePath;
    if (!active) return;
    if (!selection) {
      const tab = describeTab(active);
      return tab.path && workspaceFile(tab)
        ? { kind: "file", path: tab.path }
        : undefined;
    }
    const doc = this.activeDocument;
    const view = this.views.get(this.layout.activeGroupId);
    const range = view?.getSelection();
    if (!doc || !range || range.isEmpty()) return;
    return {
      kind: "selection",
      path: doc.path,
      startLine: range.startLineNumber,
      endLine: range.endLineNumber,
      text: doc.model.getValueInRange(range),
    };
  }

  singleLineSelection() {
    const view = this.views.get(this.layout.activeGroupId);
    const selection = view?.getSelection();
    if (
      !selection ||
      selection.isEmpty() ||
      selection.startLineNumber !== selection.endLineNumber
    )
      return;
    return view?.getModel()?.getValueInRange(selection);
  }

  revealMatch(
    path: string,
    line: number,
    start: number,
    end: number,
    focus: boolean,
  ) {
    if (!this.contains(path)) return;
    const group = this.layout.activeGroupId;
    const previous = this.activePath;
    rememberFile(this.workspace.id, path);
    this.revealPending.set(group, { path, line, start, end, focus });
    if (!focus) this.focusNext = null;
    this.update(selectTab(this.layout, group, path), focus);
    const view = this.views.get(group);
    if (previous === path && view) this.applyReveal(group, path, view);
  }

  private applyReveal(group: string, path: string, view: View) {
    const target = this.revealPending.get(group);
    const model = view.getModel();
    if (!target || target.path !== path || !model) return;
    this.revealPending.delete(group);
    const line = Math.max(1, Math.min(target.line, model.getLineCount()));
    const selection = model.validateRange({
      startLineNumber: line,
      endLineNumber: line,
      startColumn: target.start,
      endColumn: target.end,
    });
    view.setSelection(selection);
    view.revealRangeInCenter(selection);
    if (target.focus) view.focus();
    this.reportStatus(group, view);
  }

  previewMarkdown(side: boolean) {
    const doc = this.activeDocument;
    if (!doc || doc.languageId !== "markdown") return;
    const key = tabKey("markdown-preview", doc.path);
    let layout = this.layout;
    let group = layout.activeGroupId;
    if (side) {
      const index = layout.groups.findIndex(({ id }) => id === group);
      const right = layout.groups[index + 1];
      if (right) group = right.id;
      else {
        group = crypto.randomUUID();
        layout = splitRight(layout, group);
        layout = removeTab(
          selectTab(layout, group, key),
          group,
          doc.path,
          false,
        );
      }
    }
    const next = selectTab(layout, group, key);
    this.update(
      side ? { ...next, activeGroupId: this.layout.activeGroupId } : next,
      false,
    );
  }

  reopenAsText() {
    if (!this.activePath) return;
    const { path, kind } = describeTab(this.activePath);
    if (kind !== "image" || imageMime(path) !== "image/svg+xml") return;
    const group = this.layout.activeGroupId;
    const layout = selectTab(this.layout, group, path);
    this.update(removeTab(layout, group, this.activePath, false));
  }

  async format(doc = this.activeDocument) {
    if (!doc) return;
    if (this.languageClient?.supports(doc.model)) {
      await this.languageClient.format(doc.model);
      return;
    }
    const view = [...this.views.values()].find(
      (editor) => editor.getModel() === doc.model,
    );
    if (view) {
      await view.getAction("editor.action.formatDocument")?.run();
      return;
    }
    const monaco = await loadMonaco();
    if (!this.alive || this.ready(doc.path)?.model !== doc.model) return;
    const temporary = monaco.editor.create(document.createElement("div"), {
      model: doc.model,
    });
    try {
      await temporary.getAction("editor.action.formatDocument")?.run();
    } finally {
      temporary.dispose();
    }
  }

  formatCommand() {
    return this.format().catch(showError);
  }

  get activeView() {
    return this.views.get(this.layout.activeGroupId);
  }

  /** Starts or ends co-editing for this session's open documents. */
  setCollab(hook: CollabHook | null) {
    if (this.collab === hook) return;
    const previous = this.collab;
    if (previous) {
      for (const stop of this.collabViews.values()) stop();
      this.collabViews.clear();
      for (const doc of [...this.readyDocuments()]) previous.detach(doc.path);
      previous.dispose();
    }
    this.collab = hook;
    for (const doc of [...this.readyDocuments()]) {
      if (doc.shared) this.publish({ ...doc, shared: false });
      if (hook && this.contains(doc.path) && doc.diskHash !== null)
        hook.attach(doc);
    }
    if (hook)
      for (const view of this.views.values())
        this.collabViews.set(view, hook.viewBound(view));
  }

  get collaboration() {
    return this.collab;
  }

  /** State changes of a co-edited document (dirty, saved, external change). */
  applyCollabPatch(path: string, patch: CollabPatch) {
    const doc = this.ready(path);
    if (!doc) return;
    const next = { ...doc, ...patch };
    if (patch.dirty === false)
      next.savedVersionId = doc.model.getAlternativeVersionId();
    this.publish(next);
    if (patch.dirty === false) void this.recovery.forget(path);
  }

  refreshCollabReadOnly() {
    this.collab?.refreshReadOnly();
  }

  private collabViews = new Map<View, () => void>();

  bindView(group: string, path: string, view: View) {
    this.views.set(group, view);
    if (this.collab) this.collabViews.set(view, this.collab.viewBound(view));
    const saved = this.viewStates.get(group)?.get(path);
    if (saved) view.restoreViewState(saved);
    this.applyReveal(group, path, view);
    if (this.focusNext === group) {
      this.focusNext = null;
      view.focus();
    }
    return () => {
      this.collabViews.get(view)?.();
      this.collabViews.delete(view);
      if (this.views.get(group) === view) this.views.delete(group);
      if (
        !this.layout.groups.some(
          ({ id, tabs }) => id === group && tabs.includes(path),
        )
      )
        return;
      let groupStates = this.viewStates.get(group);
      if (!groupStates) {
        groupStates = new Map();
        this.viewStates.set(group, groupStates);
      }
      groupStates.set(path, view.saveViewState());
    };
  }

  reportStatus(group: string, view: View) {
    if (this.layout.activeGroupId !== group) return;
    const position = view.getPosition();
    const selection = view.getSelection();
    const model = view.getModel();
    if (!position || !model) return;
    const options = model.getOptions();
    editorStore.setState({
      status: {
        line: position.lineNumber,
        column: position.column,
        selected: selection ? model.getValueLengthInRange(selection) : 0,
        tabSize: options.tabSize,
        spaces: options.insertSpaces,
      },
    });
  }

  activateGroup(group: string) {
    if (this.layout.activeGroupId !== group)
      this.update({ ...this.layout, activeGroupId: group }, false);
  }

  async changeLanguage(languageId: string) {
    const doc = this.activeDocument;
    if (!doc) return;
    const monaco = await loadMonaco();
    if (this.ready(doc.path)?.model !== doc.model) return;
    monaco.editor.setModelLanguage(doc.model, languageId);
    const languageName =
      monaco.languages.getLanguages().find(({ id }) => id === languageId)
        ?.aliases?.[0] ?? languageId;
    this.publish({
      ...(this.ready(doc.path) ?? doc),
      languageId,
      languageName,
    });
  }

  changeEol(eol: "lf" | "crlf") {
    this.activeDocument?.model.pushEOL(eol === "crlf" ? 1 : 0);
  }

  changeIndentation(insertSpaces: boolean, tabSize: number) {
    this.activeDocument?.model.updateOptions({
      insertSpaces,
      tabSize,
      indentSize: tabSize,
    });
  }

  goToLine() {
    const view = this.views.get(this.layout.activeGroupId);
    view?.focus();
    void view?.getAction("editor.action.gotoLine")?.run().catch(showError);
  }

  async movePath(from: string, to: string) {
    const affected = [...this.docs.keys()].filter(
      (path) => remapPath(from, to, path) !== path,
    );
    for (const path of affected) {
      clearTimeout(this.autoSaveTimers.get(path));
      this.autoSaveTimers.delete(path);
    }
    try {
      await Promise.all(affected.map((path) => this.saves.get(path)));
      const occupied = [...this.readyDocuments()].some(
        (doc) =>
          doc.dirty &&
          remapPath(to, from, doc.path) !== doc.path &&
          !affected.includes(doc.path),
      );
      if (occupied)
        throw new HostError(
          "already_exists",
          "The destination has an open document with unsaved changes.",
        );
      await this.host.call("fs.rename", { from, to });
      const monaco = affected.some((path) => this.ready(path))
        ? await loadMonaco()
        : undefined;
      if (!this.alive) return;
      const remap = (path: string) => {
        const tab = describeTab(path);
        return workspaceFile(tab)
          ? tabKey(tab.kind, remapPath(from, to, tab.path), tab.staged)
          : path;
      };
      const removed: editor.ITextModel[] = [];
      const moved: Promise<unknown>[] = [];
      for (const path of affected) {
        const doc = this.ready(path);
        if (!doc || !monaco) {
          this.docs.delete(path);
          continue;
        }
        const nextPath = remap(path);
        const language = languageForPath(monaco, nextPath);
        const existing = this.ready(nextPath);
        if (existing && existing.model !== doc.model) {
          disposeTextModel(existing.model);
          this.docs.delete(nextPath);
        }
        const model = retargetModel(
          monaco,
          doc.model,
          nextPath,
          language?.id ?? "plaintext",
        );
        for (const [id, view] of this.views) {
          if (view.getModel() !== doc.model) continue;
          const states = this.viewStates.get(id) ?? new Map();
          states.set(nextPath, view.saveViewState());
          this.viewStates.set(id, states);
        }
        this.docs.delete(path);
        this.docs.set(nextPath, {
          ...doc,
          path: nextPath,
          model,
          languageId: model.getLanguageId(),
          languageName: language?.aliases?.[0] ?? "Plain Text",
        });
        model.onDidChangeContent(() => this.edited(nextPath));
        const options = this.readOptions.get(path);
        this.readOptions.delete(path);
        if (options) this.readOptions.set(nextPath, options);
        const disk = this.diskVersions.get(path);
        this.diskVersions.delete(path);
        if (disk) this.diskVersions.set(nextPath, disk);
        removed.push(doc.model);
        if (doc.dirty) {
          moved.push(
            this.host
              .call("recovery.put", {
                workspaceId: this.workspace.id,
                path: nextPath,
                content: model.getValue(),
                baseHash: doc.diskHash,
              })
              .then(() => this.recovery.forget(path))
              .catch(showError),
          );
        } else moved.push(this.recovery.forget(path));
      }
      for (const states of this.viewStates.values()) {
        for (const [path, state] of [...states]) {
          const next = remap(path);
          if (next !== path) {
            if (!states.has(next)) states.set(next, state);
            states.delete(path);
          }
        }
      }
      for (const [id, diff] of [...this.diffs]) {
        const next = remap(id);
        if (id !== next) {
          this.diffs.delete(id);
          this.diffs.set(next, { ...diff, path: remap(diff.path) });
        }
      }
      editorStore.setState({ documents: new Map(this.docs) });
      this.update(
        {
          ...this.layout,
          groups: this.layout.groups.map((group) => ({
            ...group,
            tabs: Array.from(new Set(group.tabs.map(remap))),
            activePath: group.activePath ? remap(group.activePath) : null,
          })),
          closed: this.layout.closed.map(remap),
        },
        false,
      );
      for (const model of removed) disposeTextModel(model);
      await Promise.all(moved);
    } finally {
      for (const path of affected) {
        const renamed = remapPath(from, to, path);
        this.scheduleAutoSave(this.docs.has(renamed) ? renamed : path);
      }
    }
  }

  deletedPath(path: string) {
    let layout = this.layout;
    for (const group of this.layout.groups) {
      for (const tab of group.tabs) {
        const { path: source, kind } = describeTab(tab);
        if (remapPath(path, "", source) === source) continue;
        const doc = this.ready(source);
        if (
          (editableTab(describeTab(tab)) || kind === "markdown-preview") &&
          doc?.dirty
        ) {
          this.diskVersions.delete(source);
          this.publish({ ...doc, external: "deleted" });
          this.scheduleAutoSave(source);
        } else layout = removeTab(layout, group.id, tab, false);
      }
    }
    this.update(layout, false);
    this.disposeUnused();
  }

  async close(group: string, path: string) {
    if (this.runningClose) return;
    this.runningClose = true;
    try {
      const other = this.layout.groups.some(
        ({ id, tabs }) => id !== group && tabs.includes(path),
      );
      const tab = describeTab(path);
      const remaining = this.layout.groups.some(({ id, tabs }) =>
        tabs.some((key) => {
          const other = describeTab(key);
          return (
            !(id === group && key === path) &&
            other.path === tab.path &&
            (editableTab(other) || other.kind === "markdown-preview")
          );
        }),
      );
      if (
        !other &&
        !remaining &&
        (editableTab(tab) || tab.kind === "markdown-preview") &&
        !(await this.approveClose([tab.path]))
      )
        return;
      let next = removeTab(this.layout, group, path);
      if (
        !other &&
        !remaining &&
        (editableTab(tab) || tab.kind === "markdown-preview")
      ) {
        for (const item of next.groups)
          next = removeTab(next, item.id, DIFF_PREFIX + tab.path, false);
      }
      this.update(next);
      this.disposeUnused();
    } catch (error) {
      showError(error);
    } finally {
      this.runningClose = false;
    }
  }

  async closeAll() {
    if (this.runningClose) return;
    this.runningClose = true;
    try {
      const paths = [
        ...new Set(
          this.layout.groups.flatMap((group) =>
            group.tabs.map((key) => describeTab(key).path),
          ),
        ),
      ];
      if (!(await this.approveClose(paths))) return;
      let next = this.layout;
      for (const group of this.layout.groups) {
        for (const path of group.tabs) next = removeTab(next, group.id, path);
      }
      this.update(next);
      this.disposeUnused();
    } finally {
      this.runningClose = false;
    }
  }

  async leave() {
    if (this.runningClose) return false;
    this.runningClose = true;
    try {
      if (!(await this.approveClose([...this.docs.keys()]))) return false;
      await flushWorkspaceState(this.host, this.workspace.id);
      return true;
    } finally {
      this.runningClose = false;
    }
  }

  private async approveClose(paths: string[]) {
    const discarded: string[] = [];
    for (const path of paths) {
      const saving = this.saves.get(path);
      if (saving) await saving;
      if (!this.ready(path)?.dirty) continue;
      const action = await confirm({
        title: text("editor.dialog.unsaved.title", { name: fileName(path) }),
        body: "Your changes will be lost if you don’t save them.",
        actions: [
          { id: "save", label: "Save", variant: "primary" },
          { id: "discard", label: "Don't Save" },
          CANCEL,
        ],
        cancelId: CANCEL.id,
      });
      if (action === "cancel") return false;
      if (
        action === "save" &&
        (!(await this.save(path)) || this.ready(path)?.dirty)
      )
        return false;
      if (action === "discard") discarded.push(path);
    }
    await Promise.all(
      discarded.map((path) => {
        clearTimeout(this.autoSaveTimers.get(path));
        this.autoSaveTimers.delete(path);
        return this.recovery.forget(path);
      }),
    );
    return true;
  }

  protected disposeUnused() {
    const retained = new Set(this.layout.groups.flatMap(({ tabs }) => tabs));
    for (const [path, diff] of this.diffs) {
      if (!retained.has(path)) {
        disposeTextModel(diff.original);
        this.diffs.delete(path);
      }
    }
    for (const [path] of this.docs) {
      if (
        [...retained].some((key) => {
          const tab = describeTab(key);
          return (
            tab.path === path &&
            tab.kind !== "image" &&
            !(tab.kind === "git-diff" && tab.staged)
          );
        })
      )
        continue;
      // Outstanding loads publish only while the path is still in a group.
      if (this.reads.has(path)) continue;
      this.collab?.detach(path);
      disposeTextModel(this.ready(path)?.model);
      this.docs.delete(path);
      this.readOptions.delete(path);
      this.diskVersions.delete(path);
      for (const states of this.viewStates.values()) states.delete(path);
    }
    editorStore.setState({ documents: new Map(this.docs) });
  }

  private async restoreRecovery() {
    const workspaceId = this.workspace.id;
    const { entries } = await this.host.call("recovery.list", { workspaceId });
    let restored = 0;
    for (const entry of entries) {
      if (!this.alive || !this.contains(entry.path)) continue;
      const { entry: buffer } = await this.host.call("recovery.get", {
        workspaceId,
        path: entry.path,
      });
      if (!this.alive || !buffer) continue;
      const path = entry.path;
      if (!this.layout.groups.some(({ tabs }) => tabs.includes(path))) {
        this.update(
          selectTab(this.layout, this.layout.activeGroupId, path, false),
          false,
        );
      }
      if (!this.ready(path)) await this.load(path);
      let doc = this.ready(path);
      const failure = this.docs.get(path)?.loadState;
      if (
        !doc &&
        typeof failure === "object" &&
        failure.error.code === "not_found"
      )
        doc = await this.createDocument(path);
      if (!doc || !this.alive) continue;
      if (doc.model.getValue() !== buffer.content) {
        doc.model.pushEditOperations(
          [],
          [{ range: doc.model.getFullModelRange(), text: buffer.content }],
          () => null,
        );
      }
      const updated = this.ready(path);
      if (!updated) continue;
      if (updated.diskHash && buffer.baseHash !== updated.diskHash) {
        this.diskVersions.set(path, {
          hash: updated.diskHash,
          mtimeMs: updated.mtimeMs,
        });
        this.publish({
          ...updated,
          diskHash: buffer.baseHash,
          external: "modified",
        });
        this.scheduleAutoSave(path);
      }
      restored++;
    }
    if (this.alive && restored)
      showToast(text("editor.toast.recovered", { count: restored }));
  }
  private flush = () => {
    this.recovery.flushAll();
    void flushWorkspaceState(this.host, this.workspace.id);
  };
  private onVisibility = () => {
    if (document.visibilityState === "hidden") this.flush();
  };

  dispose() {
    this.setCollab(null);
    this.alive = false;
    this.flush();
    this.disposeSettings();
    window.removeEventListener("pagehide", this.flush);
    document.removeEventListener("visibilitychange", this.onVisibility);
    for (const timer of this.autoSaveTimers.values()) clearTimeout(timer);
    for (const diff of this.diffs.values()) disposeTextModel(diff.original);
    for (const doc of this.readyDocuments()) disposeTextModel(doc.model);
  }
}
