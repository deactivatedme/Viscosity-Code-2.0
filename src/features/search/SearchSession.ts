import { text } from "../voice/strings";
import { create } from "zustand";
import { confirm } from "../../design/primitives/Dialog";
import { pickWithQuery } from "../../design/primitives/QuickPick";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { FsChange } from "../../protocol/generated/FsChange";
import type { SearchDone } from "../../protocol/generated/SearchDone";
import type { SearchListResult } from "../../protocol/generated/SearchListResult";
import type { SearchMatches } from "../../protocol/generated/SearchMatches";
import type { SearchStartParams } from "../../protocol/generated/SearchStartParams";
import { showError, showToast } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import { fileName } from "../editor/groups";
import { getSetting } from "../settings/settingsStore";
import { recentFiles } from "./openHistory";
import { parseQuickOpen } from "./quickOpenQuery";
import {
  appendMatches,
  emptyResults,
  resultRows,
  rowKey,
  stepMatch,
  toggleFile,
} from "./searchModel";
import type { ResultRow, Results } from "./searchModel";

type Criteria = Pick<
  SearchStartParams,
  "query" | "isRegex" | "caseSensitive" | "wholeWord" | "include" | "exclude"
>;
interface SearchState {
  results: Results;
  running: boolean;
  requested: boolean;
  done: SearchDone | null;
  error: string | null;
  activeKey: string | null;
  replacement: string;
}
const initial = (): SearchState => ({
  results: emptyResults(),
  running: false,
  requested: false,
  done: null,
  error: null,
  activeKey: null,
  replacement: "",
});
export const searchStore = create<SearchState>(initial);
type StreamEvent = SearchMatches | SearchDone;
export const globsFromInput = (value: string) =>
  value
    .split(",")
    .map((glob) => glob.trim())
    .filter(Boolean);

export class SearchSession {
  private serial = 0;
  private searchId: string | undefined;
  private waiting = false;
  private early = new Map<string, StreamEvent[]>();
  private criteria: Criteria | undefined;
  private stops: (() => void)[];
  private cache: { key: string; list: Promise<SearchListResult> } | undefined;

  constructor(
    private host: HostConnection,
    private editor: EditorSession,
  ) {
    searchStore.setState(initial());
    this.stops = [
      host.on("search.matches", (event) => this.stream(event)),
      host.on("search.done", (event) => this.stream(event)),
    ];
  }

  private stream(event: StreamEvent) {
    if (event.searchId === this.searchId) {
      if ("matches" in event) {
        searchStore.setState(({ results }) => ({
          results: appendMatches(results, event),
        }));
      } else {
        this.searchId = undefined;
        searchStore.setState({ done: event, running: false });
      }
    } else if (this.waiting) {
      if (this.early.size >= 32 && !this.early.has(event.searchId)) {
        const oldest = this.early.keys().next().value;
        if (oldest) this.early.delete(oldest);
      }
      const pending = this.early.get(event.searchId) ?? [];
      pending.push(event);
      this.early.set(event.searchId, pending);
    }
  }

  async run(criteria: Criteria) {
    this.cancel();
    this.criteria = criteria;
    const serial = this.serial;
    this.waiting = true;
    searchStore.setState({
      ...initial(),
      replacement: searchStore.getState().replacement,
      requested: true,
      running: true,
    });
    try {
      const { searchId } = await this.host.call("search.start", {
        ...criteria,
        root: this.editor.workspace.rootPath,
        exclude: [...criteria.exclude, ...getSetting("search.exclude")],
        useIgnoreFiles: getSetting("search.useIgnoreFiles"),
        maxResults: getSetting("search.maxResults"),
      });
      if (serial !== this.serial) {
        void this.stop(searchId);
        return;
      }
      this.waiting = false;
      this.searchId = searchId;
      for (const event of this.early.get(searchId) ?? []) this.stream(event);
      this.early.clear();
    } catch (error) {
      if (serial === this.serial) {
        this.waiting = false;
        this.early.clear();
        searchStore.setState({
          running: false,
          error: HostError.from(error).message,
        });
      }
    }
  }

  clear() {
    this.cancel();
    this.criteria = undefined;
    searchStore.setState({
      ...initial(),
      replacement: searchStore.getState().replacement,
    });
  }

  private cancel() {
    this.serial++;
    this.waiting = false;
    this.early.clear();
    if (this.searchId) void this.stop(this.searchId);
    this.searchId = undefined;
  }

  private async stop(id: string) {
    try {
      await this.host.call("search.cancel", { searchId: id });
    } catch (error) {
      if (HostError.from(error).code !== "not_found") showError(error);
    }
  }

  pick(row: ResultRow, focus: boolean) {
    searchStore.setState({ activeKey: rowKey(row) });
    if (row.kind === "file") {
      searchStore.setState(({ results }) => ({
        results: toggleFile(results, row.file.path),
      }));
    } else {
      this.editor.revealMatch(
        row.file.path,
        row.match.line,
        row.match.startColumn,
        row.match.endColumn,
        focus,
      );
    }
  }

  step(step: 1 | -1) {
    const { results, activeKey } = searchStore.getState();
    const row = stepMatch(resultRows(results), activeKey, step);
    if (row) this.pick(row, true);
  }

  async replaceAll() {
    const request = this.criteria;
    const { results, replacement, running } = searchStore.getState();
    if (!request || running || !results.count) return;
    const dirty = results.files.filter(
      (file) => this.editor.ready(file.path)?.dirty,
    );
    if (dirty.length) {
      await confirm({
        title: "Save or revert these files first",
        body: dirty.map((file) => file.relativePath).join(", "),
        cancelId: "ok",
        actions: [{ id: "ok", label: "OK", variant: "primary" }],
      });
      return;
    }
    const action = await confirm({
      title: `Replace ${results.count} occurrences across ${results.files.length} files?`,
      body: null,
      cancelId: "cancel",
      actions: [
        { id: "replace", label: "Replace", variant: "primary" },
        { id: "cancel", label: "Cancel" },
      ],
    });
    if (action !== "replace") return;
    const { totalReplacements, results: files } = await this.host.call(
      "search.replace",
      {
        root: this.editor.workspace.rootPath,
        query: request.query,
        isRegex: request.isRegex,
        caseSensitive: request.caseSensitive,
        wholeWord: request.wholeWord,
        replacement,
        paths: results.files.map((file) => file.path),
      },
    );
    showToast(
      text("search.toast.replaced", {
        count: totalReplacements,
        files: files.filter((file) => file.replacements > 0).length,
      }),
    );
    const errors = files.flatMap((file) =>
      file.error ? [`${fileName(file.path)}: ${file.error.message}`] : [],
    );
    if (errors.length) showToast(errors.join("\n"), { kind: "error" });
    if (this.criteria === request) await this.run(request);
  }

  invalidate(changes: FsChange[]) {
    if (
      changes.some(
        ({ kind }) =>
          kind === "created" || kind === "removed" || kind === "renamed",
      )
    )
      this.cache = undefined;
  }

  /** Workspace files for quick open, most recently used first. */
  async fileItems() {
    const { rootPath: root, id } = this.editor.workspace;
    const exclude = getSetting("search.exclude");
    const useIgnoreFiles = getSetting("search.useIgnoreFiles");
    const key = JSON.stringify([exclude, useIgnoreFiles]);
    if (!this.cache || this.cache.key !== key) {
      const list = this.host.call("search.listFiles", {
        root,
        exclude,
        useIgnoreFiles,
      });
      this.cache = { key, list };
      void list.catch(() => {
        if (this.cache?.list === list) this.cache = undefined;
      });
    }
    const { files, truncated } = await this.cache.list;
    const sep = root.startsWith("/") ? "/" : "\\";
    const prefix = root.endsWith(sep) ? root : root + sep;
    const ordered = new Map(
      recentFiles(id).map((path, index) => [path, index]),
    );
    const items = files.map((path) => {
      const parts = path.split("/");
      const name = parts.pop() ?? path;
      const absolute = prefix + path.replaceAll("/", sep);
      return {
        id: path,
        label: name,
        description: parts.join("/"),
        value: absolute,
        searchPath: path,
        recent: ordered.has(absolute),
      };
    });
    items.sort(
      (a, b) =>
        (ordered.get(a.value) ?? Infinity) - (ordered.get(b.value) ?? Infinity),
    );
    return { items, truncated };
  }

  /** Opens a quick-open result, honouring a `:line:column` suffix in the query. */
  openPicked(path: string, query: string) {
    const { line, column } = parseQuickOpen(query);
    if (line === undefined) this.editor.open(path);
    else this.editor.revealMatch(path, line, column ?? 1, column ?? 1, true);
  }

  async quickOpen() {
    const { items, truncated } = await this.fileItems();
    const picked = await pickWithQuery({
      placeholder: text("quickOpen.placeholder"),
      items,
      onlyRecentWhenEmpty: true,
      queryText: (query) => parseQuickOpen(query).name,
      footer: truncated ? "Showing the first 100000 files" : undefined,
    });
    if (picked) this.openPicked(picked.value, picked.query);
  }

  dispose() {
    this.cancel();
    this.stops.forEach((stop) => stop());
  }
}
