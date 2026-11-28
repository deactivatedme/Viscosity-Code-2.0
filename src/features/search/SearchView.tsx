import { useText } from "../voice/strings";
import {
  CaseSensitive,
  ChevronDown,
  ChevronRight,
  Ellipsis,
  Regex,
  WholeWord,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  IconButton,
  TextInput,
} from "../../design/primitives/controls";
import { VirtualList } from "../../design/primitives/VirtualList";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useSetting } from "../settings/settingsStore";
import { globsFromInput, searchStore, SearchSession } from "./SearchSession";
import { resultRows, rowKey, toggleFile } from "./searchModel";
import styles from "./search.module.css";

export function SearchView({
  session,
  focus,
}: {
  session: SearchSession;
  focus: { id: number; selection?: string };
}) {
  const placeholder = useText("search.placeholder");
  const noResults = useText("search.noResults");
  const searching = useText("search.searching");
  const [query, setQuery] = useState("");
  const [caseSensitive, setCase] = useState(false);
  const [wholeWord, setWord] = useState(false);
  const [isRegex, setRegex] = useState(false);
  const [include, setInclude] = useState("");
  const [exclude, setExclude] = useState("");
  const [filters, setFilters] = useState(false);
  const [replace, setReplace] = useState(false);
  const { results, activeKey, running, requested, error, done, replacement } =
    searchStore();
  const rows = useMemo(() => resultRows(results), [results]);
  const active = rows.findIndex((row) => rowKey(row) === activeKey);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const timeout = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const excludes = useSetting("search.exclude");
  const ignored = useSetting("search.useIgnoreFiles");
  const max = useSetting("search.maxResults");
  const criteria = useMemo(
    () => ({
      query,
      caseSensitive,
      wholeWord,
      isRegex,
      include: globsFromInput(include),
      exclude: globsFromInput(exclude),
    }),
    [query, caseSensitive, wholeWord, isRegex, include, exclude],
  );

  useEffect(() => {
    if (focus.id === 0) return;
    if (focus.selection !== undefined) setQuery(focus.selection);
    input.current?.focus();
    input.current?.select();
  }, [focus]);

  useEffect(() => {
    if (query.length < 2) {
      session.clear();
      return;
    }
    timeout.current = setTimeout(() => void session.run(criteria), 300);
    return () => clearTimeout(timeout.current);
  }, [session, criteria, query.length, excludes, ignored, max]);

  useEffect(() => {
    const stops = [
      registerCommand({
        id: "search.matchCase",
        title: "Match Case",
        category: "Search",
        hidden: true,
        run: () => setCase((value) => !value),
      }),
      registerCommand({
        id: "search.wholeWord",
        title: "Whole Word",
        category: "Search",
        hidden: true,
        run: () => setWord((value) => !value),
      }),
      registerCommand({
        id: "search.regex",
        title: "Use Regular Expression",
        category: "Search",
        hidden: true,
        run: () => setRegex((value) => !value),
      }),
      registerCommand({
        id: "search.toggleReplace",
        title: "Toggle Replace",
        category: "Search",
        hidden: true,
        run: () => setReplace((value) => !value),
      }),
      registerCommand({
        id: "search.toggleFilters",
        title: "Toggle Search Filters",
        category: "Search",
        hidden: true,
        run: () => setFilters((value) => !value),
      }),
      registerCommand({
        id: "search.replaceAll",
        title: "Replace All",
        category: "Search",
        hidden: true,
        run: () => session.replaceAll().catch(showError),
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [session]);

  const toggles = [
    ["search.matchCase", "Match Case", caseSensitive, CaseSensitive],
    ["search.wholeWord", "Whole Word", wholeWord, WholeWord],
    ["search.regex", "Use Regular Expression", isRegex, Regex],
  ] as const;
  const name = (index: number) => `search-result-${index}`;
  const summary =
    results.count > 0
      ? `${results.count} results in ${results.files.length} files`
      : noResults;

  return (
    <section className={styles.view} aria-label="Search view">
      <header className={styles.header}>
        <h2>Search</h2>
        <IconButton
          label="Files to Include and Exclude"
          size="sm"
          aria-pressed={filters}
          onClick={() => void runCommand("search.toggleFilters")}
        >
          <Ellipsis size={16} />
        </IconButton>
      </header>
      <div className={styles.form}>
        <div className={styles.queryLine}>
          <IconButton
            label={replace ? "Hide Replace" : "Show Replace"}
            size="sm"
            aria-expanded={replace}
            onClick={() => void runCommand("search.toggleReplace")}
          >
            {replace ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          </IconButton>
          <div className={styles.queryWrap}>
            <TextInput
              ref={input}
              aria-label="Search query"
              placeholder={placeholder}
              value={query}
              aria-invalid={!!error}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  clearTimeout(timeout.current);
                  void session.run(criteria);
                }
                if (event.key === "ArrowDown" && rows.length) {
                  event.preventDefault();
                  list.current
                    ?.querySelector<HTMLElement>('[role="tree"]')
                    ?.focus();
                  searchStore.setState({ activeKey: rowKey(rows[0]) });
                }
              }}
            />
            <div className={styles.toggles}>
              {toggles.map(([id, text, pressed, Icon]) => (
                <IconButton
                  size="sm"
                  key={id}
                  label={text}
                  aria-pressed={pressed}
                  onClick={() => void runCommand(id)}
                >
                  <Icon size={14} />
                </IconButton>
              ))}
            </div>
          </div>
        </div>
        {error && (
          <p className={styles.error} role="alert">
            {error}
          </p>
        )}
        {replace && (
          <div className={styles.replace}>
            <TextInput
              aria-label="Replace"
              placeholder="Replace"
              value={replacement}
              onChange={(event) =>
                searchStore.setState({ replacement: event.target.value })
              }
            />
            <Button
              size="sm"
              disabled={running || !results.count}
              onClick={() => void runCommand("search.replaceAll")}
            >
              Replace All
            </Button>
          </div>
        )}
        {filters && (
          <div className={styles.filters}>
            <TextInput
              placeholder="files to include"
              aria-label="Files to include"
              value={include}
              onChange={(event) => setInclude(event.target.value)}
            />
            <TextInput
              placeholder="files to exclude"
              aria-label="Files to exclude"
              value={exclude}
              onChange={(event) => setExclude(event.target.value)}
            />
          </div>
        )}
      </div>
      {requested && !error && (
        <div className={styles.summary} aria-live="polite">
          {running
            ? `${searching} ${results.count} results in ${results.files.length} files`
            : summary + (done?.truncated ? " · truncated" : "")}
        </div>
      )}
      <div className={styles.results} ref={list}>
        <VirtualList
          items={rows}
          label="Search results"
          active={active}
          itemId={name}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              const index = Math.max(
                0,
                Math.min(
                  rows.length - 1,
                  active + (event.key === "ArrowDown" ? 1 : -1),
                ),
              );
              if (rows[index])
                searchStore.setState({ activeKey: rowKey(rows[index]) });
            } else if (event.key === "Enter" && rows[active])
              session.pick(rows[active], true);
            else if (
              (event.key === "ArrowRight" || event.key === "ArrowLeft") &&
              rows[active]?.kind === "file"
            ) {
              searchStore.setState(({ results }) => ({
                results: toggleFile(
                  results,
                  rows[active].file.path,
                  event.key === "ArrowRight",
                ),
              }));
            } else return;
            event.preventDefault();
          }}
          render={(row, index) => {
            const selected = index === active;
            if (row.kind === "file") {
              const parts = row.file.relativePath.split("/");
              const file = parts.pop();
              const expanded = !results.collapsed.has(row.file.path);
              return (
                <div
                  role="treeitem"
                  aria-level={1}
                  aria-expanded={expanded}
                  aria-selected={selected}
                  id={name(index)}
                  className={styles.file}
                  onClick={(event) => {
                    event.currentTarget
                      .closest<HTMLElement>('[role="tree"]')
                      ?.focus();
                    session.pick(row, false);
                  }}
                >
                  {expanded ? (
                    <ChevronDown size={14} />
                  ) : (
                    <ChevronRight size={14} />
                  )}
                  <span>{file}</span>
                  <span className={styles.directory}>{parts.join("/")}</span>
                  <span className={styles.count}>
                    {row.file.matches.length}
                  </span>
                </div>
              );
            }
            const { preview, previewMatchStart, previewMatchEnd, line } =
              row.match;
            return (
              <div
                role="treeitem"
                aria-level={2}
                aria-selected={selected}
                id={name(index)}
                className={styles.match}
                onClick={(event) => {
                  event.currentTarget
                    .closest<HTMLElement>('[role="tree"]')
                    ?.focus();
                  session.pick(row, false);
                }}
              >
                <span className={styles.preview}>
                  {preview.slice(0, previewMatchStart)}
                  <mark>
                    {preview.slice(previewMatchStart, previewMatchEnd)}
                  </mark>
                  {preview.slice(previewMatchEnd)}
                </span>
                <span className={styles.line}>{line}</span>
              </div>
            );
          }}
        />
      </div>
    </section>
  );
}
