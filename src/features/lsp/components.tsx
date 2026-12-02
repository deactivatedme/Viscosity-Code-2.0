import { useEffect, useRef, useState } from "react";
import type { IPosition, editor } from "monaco-editor";
import { CircleAlert, CircleX, Info, X } from "lucide-react";
import {
  Button,
  IconButton,
  TextInput,
} from "../../design/primitives/controls";
import { Select, Switch } from "../../design/primitives/settingsControls";
import { showMenu } from "../../design/primitives/Menu";
import { ModalFrame } from "../../design/primitives/Dialog";
import { useAction } from "../../shell/useAction";
import { showError } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import type { TerminalSession } from "../terminal/TerminalSession";
import { editorStore } from "../editor/documents";
import { fileName } from "../editor/groups";
import { lspStore, problems } from "./store";
import { position } from "./positions";
import type { LanguageClient } from "./client";
import { PanelTestResults } from "../dashboard/PanelTestResults";
import styles from "./lsp.module.css";

export function PanelTabs({ terminal }: { terminal?: TerminalSession }) {
  const panel = lspStore((state) => state.panel);
  const state = lspStore();
  const count = problems(state).length;
  const showTerminal = useAction(
    "panel.terminal",
    "Show Terminal",
    "View",
    () => {
      lspStore.setState({ panel: null });
      terminal?.show(true);
    },
  );
  const showProblems = useAction(
    "lsp.showProblems",
    "Show Problems",
    "View",
    () => lspStore.setState({ panel: "problems" }),
  );
  const selectOutput = useAction(
    "panel.output",
    "Show Output Panel",
    "View",
    () => lspStore.setState({ panel: "output" }),
  );
  const selectTests = useAction(
    "panel.testResults",
    "Show Test Results",
    "View",
    () => lspStore.setState({ panel: "tests" }),
  );
  return (
    <div className={styles.tabs} role="tablist" aria-label="Bottom panel">
      {panel && (
        <button
          type="button"
          role="tab"
          aria-selected={false}
          onClick={showTerminal}
        >
          Terminal
        </button>
      )}
      <button
        type="button"
        role="tab"
        aria-selected={panel === "problems"}
        onClick={showProblems}
      >
        Problems{count ? ` (${count})` : ""}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={panel === "output"}
        onClick={selectOutput}
      >
        Output
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={panel === "tests"}
        onClick={selectTests}
      >
        Test results
      </button>
    </div>
  );
}

export function ProblemsOutput({
  session,
  terminal,
}: {
  session: EditorSession;
  terminal?: TerminalSession;
}) {
  const state = lspStore();
  const [query, setQuery] = useState("");
  const [errorsOnly, setErrorsOnly] = useState(false);
  const log = useRef<HTMLPreElement>(null);
  const close = useAction("panel.close", "Close Bottom Panel", "View", () => {
    lspStore.setState({ panel: null });
    terminal?.show(false);
  });
  const clear = useAction("panel.clearOutput", "Clear Output", "View", () =>
    lspStore.setState(({ output }) => ({
      output: { ...output, [state.channel]: "" },
    })),
  );
  const filtered = problems(state).filter(
    ({ severity, message, path, source, code }) =>
      (!errorsOnly || severity === 1) &&
      `${path} ${message} ${source ?? ""} ${code ?? ""}`
        .toLowerCase()
        .includes(query.toLowerCase()),
  );
  const grouped = new Map<string, typeof filtered>();
  for (const item of filtered) {
    const items = grouped.get(item.path) ?? [];
    items.push(item);
    grouped.set(item.path, items);
  }
  const output = state.output[state.channel];
  useEffect(() => {
    if (log.current) log.current.scrollTop = log.current.scrollHeight;
  }, [output]);
  if (!state.panel) return null;
  return (
    <section
      className={styles.panel}
      aria-label={
        state.panel === "problems"
          ? "Problems panel"
          : state.panel === "tests"
            ? "Test results panel"
            : "Output panel"
      }
    >
      <header className={styles.header}>
        <PanelTabs terminal={terminal} />
        <IconButton label="Close Panel" onClick={close}>
          <X size={14} />
        </IconButton>
      </header>
      {state.panel === "tests" ? (
        <PanelTestResults
          host={session.connection}
          workspaceId={session.workspace.id}
        />
      ) : state.panel === "output" ? (
        <>
          <div className={styles.filter}>
            <Select
              label="Output channel"
              value={state.channel}
              options={Object.keys(state.output)}
              onChange={(channel) => lspStore.setState({ channel })}
            />
            <Button size="sm" onClick={clear}>
              Clear
            </Button>
          </div>
          <pre
            className={styles.log}
            ref={log}
            aria-label={`${state.channel} output`}
          >
            {output}
          </pre>
        </>
      ) : (
        <>
          <div className={styles.filter}>
            <TextInput
              aria-label="Filter problems"
              placeholder="Filter problems"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            <label>
              <Switch
                label="Errors only"
                checked={errorsOnly}
                onChange={setErrorsOnly}
              />{" "}
              Errors only
            </label>
          </div>
          <div className={styles.tree} role="tree" aria-label="Problems">
            {grouped.size === 0 && <p>No problems</p>}
            {[...grouped]
              .sort(([a], [b]) => a.localeCompare(b))
              .map(([path, items]) => (
                <div role="treeitem" aria-expanded="true" key={path}>
                  <h3 title={path}>
                    {fileName(path)} <small>{items.length}</small>
                  </h3>
                  <div role="group">
                    {items.map((item, index) => {
                      const { start, end } = item.range;
                      const Icon =
                        item.severity === 1
                          ? CircleX
                          : item.severity === 2
                            ? CircleAlert
                            : Info;
                      return (
                        <button
                          type="button"
                          role="treeitem"
                          className={styles.problem}
                          key={index}
                          data-severity={item.severity}
                          onClick={() =>
                            session.revealMatch(
                              path,
                              start.line + 1,
                              start.character + 1,
                              end.character + 1,
                              true,
                            )
                          }
                        >
                          <Icon size={14} />
                          <span>{item.message}</span>
                          <small>
                            {item.source}
                            {item.code === null ? "" : `(${item.code})`} ·{" "}
                            {start.line + 1}:{start.character + 1}
                          </small>
                        </button>
                      );
                    })}
                  </div>
                </div>
              ))}
          </div>
        </>
      )}
    </section>
  );
}

export function LanguageStatus({ client }: { client: LanguageClient }) {
  const state = lspStore();
  const active = editorStore((state) => state.layout);
  const server = active && client.currentServer();
  const count = problems(state);
  const show = useAction("lsp.statusProblems", "Show Problems", "View", () =>
    lspStore.setState({ panel: "problems" }),
  );
  return (
    <>
      <button
        type="button"
        data-status-control=""
        title="Show Problems"
        aria-label={`${count.filter(({ severity }) => severity === 1).length} errors, ${count.filter(({ severity }) => severity === 2).length} warnings`}
        onClick={show}
      >
        ⊘ {count.filter(({ severity }) => severity === 1).length} ⚠{" "}
        {count.filter(({ severity }) => severity === 2).length}
      </button>
      {server && (
        <button
          type="button"
          data-status-control=""
          title={server.progress ?? server.version ?? server.command}
          onClick={(event) =>
            showMenu({ anchor: event.currentTarget }, [
              { command: "lsp.restart" },
              { command: "lsp.showOutput" },
            ])
          }
        >
          {server.name ?? fileName(server.command)}:{" "}
          {server.state.replaceAll("_", " ")}
          {server.progress ? ` · ${server.progress}` : ""}
        </button>
      )}
    </>
  );
}

export type RenameRequest = {
  client: LanguageClient;
  model: editor.ITextModel;
  cursor: IPosition;
};

export function RenamePrompt({
  request,
  close,
}: {
  request: RenameRequest;
  close(): void;
}) {
  const { client, model, cursor } = request;
  const [name, setName] = useState(model.getWordAtPosition(cursor)?.word ?? "");
  const valid = name.trim() !== "";
  useEffect(() => {
    let live = true;
    void client
      .prepareRename(model, position(cursor))
      .then((placeholder) => {
        if (live && placeholder) setName(placeholder);
      })
      .catch(showError);
    return () => {
      live = false;
    };
  }, [client, model, cursor]);
  return (
    <ModalFrame label="New symbol name" cancel={close}>
      <form
        className={styles.rename}
        onSubmit={(event) => {
          event.preventDefault();
          if (!valid) return;
          close();
          void client
            .rename(model, position(cursor), name.trim())
            .catch(showError);
        }}
      >
        <h2>Rename symbol</h2>
        <TextInput
          aria-label="New name"
          value={name}
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) => setName(event.target.value)}
          data-initial-focus=""
        />
        <div className={styles.filter}>
          <Button type="button" onClick={close}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={!valid}>
            Continue
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
