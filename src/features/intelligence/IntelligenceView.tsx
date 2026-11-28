import { useEffect, useId, useMemo, useState } from "react";
import { Box, Braces, Code, Network } from "lucide-react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Switch } from "../../design/primitives/settingsControls";
import type { IndexDependencies } from "../../protocol/generated/IndexDependencies";
import type { IndexGraph } from "../../protocol/generated/IndexGraph";
import type { IndexSymbol } from "../../protocol/generated/IndexSymbol";
import { runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import { fileName } from "../editor/groups";
import { intelligence, revealSymbol } from "./client";
import { arrangeGraph } from "./model";
import styles from "./intelligence.module.css";

const nameOf = (editor: EditorSession, path: string) =>
  path.slice(editor.workspace.rootPath.length + 1) || fileName(path);

export function IntelligenceSidebar({ editor }: { editor: EditorSession }) {
  const status = intelligence((state) => state.status);
  const progress = intelligence((state) => state.progress);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<IndexSymbol[]>([]);
  useEffect(() => {
    let live = true;
    if (!query.trim() || status?.state === "disabled") return;
    const timer = window.setTimeout(() => {
      void editor.connection
        .call("index.symbols", { workspaceId: editor.workspace.id, query })
        .then((symbols) => {
          if (live) setResults(symbols);
        })
        .catch(showError);
    }, 120);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [editor, query, status?.state, status?.lastIndexedAt]);
  return (
    <section className={styles.side} aria-label="Project Intelligence">
      <h2>Project Intelligence</h2>
      {status ? (
        <>
          <p>
            {status.state === "disabled"
              ? "Index disabled in Settings"
              : `${status.files} files · ${status.symbols} symbols`}
          </p>
          <p>
            {status.languages
              .map(({ lang, files }) => `${lang} ${files}`)
              .join(" · ")}
          </p>
          {status.lastIndexedAt && (
            <p>Indexed {new Date(status.lastIndexedAt).toLocaleString()}</p>
          )}
          {(status.skipped.binary > 0 || status.skipped.tooLarge > 0) && (
            <p>
              Skipped {status.skipped.binary} binary · {status.skipped.tooLarge}{" "}
              large
            </p>
          )}
          {status.state === "indexing" && progress?.total ? (
            <label>
              Indexing {progress.done} / {progress.total}
              <progress
                value={progress.done}
                max={progress.total}
                aria-label="Project indexing progress"
              />
            </label>
          ) : null}
        </>
      ) : (
        <p>Loading index…</p>
      )}
      <div className={styles.row}>
        <Button
          size="sm"
          onClick={() => void runCommand("index.rebuild")}
          disabled={status?.state === "disabled"}
        >
          Rebuild
        </Button>
        <Button
          size="sm"
          onClick={() => void runCommand("intelligence.openMap")}
        >
          Architecture Map
        </Button>
        <Button
          size="sm"
          onClick={() => void runCommand("intelligence.openMemory")}
        >
          Project Memory
        </Button>
      </div>
      <TextInput
        aria-label="Search symbols"
        placeholder="Search symbols"
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      {query.trim() &&
        results.map((symbol) => {
          const Icon =
            symbol.kind === "function" || symbol.kind === "method"
              ? Braces
              : ["class", "struct", "enum", "interface", "trait"].includes(
                    symbol.kind,
                  )
                ? Box
                : Code;
          return (
            <button
              type="button"
              className={styles.symbol}
              key={`${symbol.path}:${symbol.startLine}:${symbol.startCol}`}
              onClick={() => revealSymbol(editor, symbol)}
              title={symbol.signature}
            >
              <Icon size={15} aria-label={symbol.kind} />
              <span>
                {symbol.name}
                <small>
                  {symbol.container ? symbol.container + " · " : ""}
                  {nameOf(editor, symbol.path)}
                </small>
              </span>
            </button>
          );
        })}
    </section>
  );
}

function jump(editor: EditorSession, path: string, line: number) {
  editor.revealMatch(path, line, 1, 1, true);
}

export function ArchitectureMap({ editor }: { editor: EditorSession }) {
  const marker = useId();
  const status = intelligence((state) => state.status);
  const [directory, setDirectory] = useState<string>();
  const [external, setExternal] = useState(false);
  const [weight, setWeight] = useState(1);
  const [graph, setGraph] = useState<IndexGraph>();
  const [selected, setSelected] = useState<string>();
  const [hover, setHover] = useState<string>();
  useEffect(() => {
    let live = true;
    void editor.connection
      .call("index.graph", {
        workspaceId: editor.workspace.id,
        scope: directory === undefined ? "directories" : { directory },
        includeExternal: external,
      })
      .then((value) => {
        if (live) setGraph(value);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [editor, directory, external, status?.lastIndexedAt, status?.state]);
  const edges = useMemo(
    () => graph?.edges.filter((edge) => edge.weight >= weight) ?? [],
    [graph, weight],
  );
  const arranged = useMemo(
    () => arrangeGraph(graph?.nodes ?? [], edges),
    [edges, graph],
  );
  const coordinates = new Map(
    arranged.map((item) => [
      item.id,
      { x: item.layer * 192 + 16, y: item.row * 74 + 16 },
    ]),
  );
  const focus = hover ?? selected;
  const active = arranged.find(({ id }) => id === focus);
  const connected = edges
    .filter(({ from, to }) => from === focus || to === focus)
    .slice()
    .sort((a, b) => b.weight - a.weight);
  const labels = new Map(arranged.map(({ id, label }) => [id, label]));
  const width = Math.max(
    400,
    ...[...coordinates.values()].map(({ x }) => x + 166),
  );
  const height = Math.max(
    320,
    ...[...coordinates.values()].map(({ y }) => y + 66),
  );
  const parts = directory?.split("/").filter(Boolean) ?? [];
  return (
    <section className={styles.page} aria-label="Architecture Map">
      <header className={styles.row}>
        <h2>Architecture Map</h2>
        <label>
          <Switch
            label="Include external packages"
            checked={external}
            onChange={setExternal}
          />{" "}
          Include external packages
        </label>
        <label>
          Minimum weight{" "}
          <TextInput
            type="number"
            min={1}
            value={weight}
            onChange={(event) =>
              setWeight(Math.max(1, Number(event.target.value) || 1))
            }
            aria-label="Minimum weight"
          />
        </label>
      </header>
      <nav aria-label="Map directory" className={styles.row}>
        <Button
          size="sm"
          onClick={() => {
            setDirectory(undefined);
            setSelected(undefined);
            setHover(undefined);
          }}
        >
          Workspace
        </Button>
        {parts.map((name, index) => (
          <Button
            key={index}
            size="sm"
            onClick={() => {
              setDirectory(parts.slice(0, index + 1).join("/"));
              setSelected(undefined);
              setHover(undefined);
            }}
          >
            {name}
          </Button>
        ))}
      </nav>
      {status?.state === "disabled" ? (
        <p>The index is disabled in Settings.</p>
      ) : !arranged.length ? (
        <p>
          {status?.state === "indexing"
            ? "Building the project index…"
            : "No indexed files in this scope."}
        </p>
      ) : (
        <div className={styles.map}>
          <div className={styles.canvas}>
            <svg
              aria-label="Dependency graph"
              width={width}
              height={height}
              viewBox={`0 0 ${width} ${height}`}
            >
              <defs>
                <marker
                  id={marker}
                  markerWidth={8}
                  markerHeight={8}
                  refX={7}
                  refY={4}
                  orient="auto"
                >
                  <path d="M0 0 L8 4 L0 8Z" fill="context-stroke" />
                </marker>
              </defs>
              {edges.map((edge) => {
                const a = coordinates.get(edge.from),
                  b = coordinates.get(edge.to);
                if (!a || !b) return null;
                const rightward = b.x > a.x;
                const sameColumn = b.x === a.x;
                const start = rightward || sameColumn ? a.x + 146 : a.x;
                const end = rightward ? b.x : b.x + 146;
                const bend =
                  Math.max(24, Math.abs(end - start) * 0.45) *
                  (rightward || sameColumn ? 1 : -1);
                const endBend = sameColumn ? bend : -bend;
                const lane = rightward ? 20 : 32;
                return (
                  <path
                    key={`${edge.from}:${edge.to}`}
                    data-dependency="true"
                    data-active={edge.from === focus || edge.to === focus}
                    className={styles.edge}
                    fill="none"
                    strokeWidth={Math.min(6, 1 + Math.log2(edge.weight))}
                    markerEnd={`url(#${marker})`}
                    d={`M${start} ${a.y + lane} C${start + bend} ${a.y + lane} ${end + endBend} ${b.y + lane} ${end} ${b.y + lane}`}
                  >
                    <title>
                      {labels.get(edge.from)} → {labels.get(edge.to)} ·{" "}
                      {edge.weight} imports
                    </title>
                  </path>
                );
              })}
              {arranged.map((node) => {
                const point = coordinates.get(node.id);
                if (!point) return null;
                const activate = () => {
                  setSelected(node.id);
                  setHover(undefined);
                  const target = node.id.slice(node.id.indexOf(":") + 1);
                  if (node.kind === "directory")
                    setDirectory(target === "." ? "" : target);
                  else if (node.kind === "file")
                    editor.open(
                      editor.workspace.rootPath +
                        editor.pathSeparator +
                        target.replaceAll("/", editor.pathSeparator),
                    );
                };
                return (
                  <g
                    key={node.id}
                    transform={`translate(${point.x}, ${point.y})`}
                    role="button"
                    tabIndex={0}
                    aria-label={node.label}
                    data-active={focus === node.id}
                    className={styles.node}
                    onMouseEnter={() => {
                      setHover(node.id);
                      setSelected(node.id);
                    }}
                    onMouseLeave={() => setHover(undefined)}
                    onFocus={() => setSelected(node.id)}
                    onClick={activate}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" || event.key === " ") {
                        event.preventDefault();
                        activate();
                      }
                    }}
                  >
                    <title>
                      {node.label} · {node.files} files · {node.symbols} symbols
                    </title>
                    <rect width={146} height={50} rx={8} />
                    <text x={10} y={20}>
                      {node.label.length > 19
                        ? node.label.slice(0, 18) + "…"
                        : node.label}
                    </text>
                    <text x={10} y={38} className={styles.count}>
                      {node.kind === "external"
                        ? "External"
                        : `${node.files} ${node.files === 1 ? "file" : "files"}`}
                    </text>
                  </g>
                );
              })}
            </svg>
          </div>
          <aside aria-label="Node dependencies" className={styles.details}>
            <h3>{active?.label ?? "Dependencies"}</h3>
            {!active ? (
              <p>Focus or hover a node to inspect its imports.</p>
            ) : connected.length === 0 ? (
              <p>No matching edges for this node.</p>
            ) : (
              connected.slice(0, 12).map((edge) => (
                <div key={`${edge.from}:${edge.to}`}>
                  <h4>
                    {edge.from === focus ? "Imports" : "Imported by"}{" "}
                    {labels.get(edge.from === focus ? edge.to : edge.from)} ·{" "}
                    {edge.weight}
                  </h4>
                  {edge.locations.slice(0, 30).map(({ path, line }, i) => (
                    <Button
                      key={i}
                      size="sm"
                      onClick={() => jump(editor, path, line)}
                    >
                      {nameOf(editor, path)}:{line}
                    </Button>
                  ))}
                </div>
              ))
            )}
          </aside>
        </div>
      )}
      {graph?.truncated && <p>Map limited to {graph.nodes.length} nodes.</p>}
      <footer>
        Based on static import statements resolved inside this workspace.
        Dynamic imports and runtime wiring are not shown.
      </footer>
    </section>
  );
}

export function FileDependencies({ editor }: { editor: EditorSession }) {
  const path = intelligence((state) => state.dependencyPath);
  const last = intelligence((state) => state.status?.lastIndexedAt);
  const [dependencies, setDependencies] = useState<IndexDependencies>();
  useEffect(() => {
    if (!path) return;
    let active = true;
    void editor.connection
      .call("index.dependencies", { workspaceId: editor.workspace.id, path })
      .then((value) => {
        if (active) setDependencies(value);
      })
      .catch(showError);
    return () => {
      active = false;
    };
  }, [editor, path, last]);
  if (!path) return null;
  const close = () => intelligence.setState({ dependencyPath: undefined });
  return (
    <ModalFrame label={`Dependencies for ${fileName(path)}`} cancel={close}>
      <section className={styles.form}>
        <h2>
          <Network size={16} /> Dependencies for {fileName(path)}
        </h2>
        <h3>Imports</h3>
        {!dependencies?.imports.length && <p>No indexed imports</p>}
        {dependencies?.imports.map((item, i) => (
          <Button
            key={i}
            onClick={() => {
              close();
              editor.open(item.resolvedPath ?? path);
              if (!item.resolvedPath) jump(editor, path, item.line);
            }}
          >
            {item.raw} ·{" "}
            {item.resolvedPath ? nameOf(editor, item.resolvedPath) : "External"}{" "}
            · line {item.line}
          </Button>
        ))}
        <h3>Imported by</h3>
        {!dependencies?.importedBy.length && <p>No indexed importers</p>}
        {dependencies?.importedBy.map((item, i) => (
          <Button
            key={i}
            onClick={() => {
              close();
              jump(editor, item.path, item.line);
            }}
          >
            {nameOf(editor, item.path)}:{item.line}
          </Button>
        ))}
        <Button onClick={close}>Close</Button>
      </section>
    </ModalFrame>
  );
}
