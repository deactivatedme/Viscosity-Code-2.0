import { useEffect, useState } from "react";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Button, TextInput } from "../../design/primitives/controls";
import type { IndexContextFile } from "../../protocol/generated/IndexContextFile";
import { showError } from "../../shell/toasts";
import type { EditorSession } from "../editor/EditorSession";
import styles from "./intelligence.module.css";

export function RelevantFiles({
  editor,
  draft,
  add,
  close,
}: {
  editor: EditorSession;
  draft: string;
  add(files: string[]): void;
  close(): void;
}) {
  const [query, setQuery] = useState(draft);
  const [results, setResults] = useState<IndexContextFile[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [searching, setSearching] = useState(false);
  useEffect(() => {
    if (!query.trim()) return;
    let live = true;
    const timer = window.setTimeout(() => {
      setSearching(true);
      void editor.connection
        .call("index.context", { workspaceId: editor.workspace.id, query })
        .then((items) => {
          if (live) setResults(items);
        })
        .catch((error: unknown) => {
          if (live) showError(error);
        })
        .finally(() => {
          if (live) setSearching(false);
        });
    }, 100);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [editor, query]);
  return (
    <ModalFrame label="Find Relevant Files" cancel={close}>
      <section className={styles.form}>
        <h2>Find Relevant Files</h2>
        <TextInput
          aria-label="Context query"
          value={query}
          onChange={(event) => {
            setResults([]);
            setSelected([]);
            setQuery(event.target.value);
            setSearching(false);
          }}
          data-initial-focus=""
        />
        {query.trim() && !results.length && (
          <p>
            {searching
              ? "Searching the project index…"
              : "No indexed files match."}
          </p>
        )}
        {results.map(({ path, reasons }) => (
          <label key={path} className={styles.relevant}>
            <input
              type="checkbox"
              checked={selected.includes(path)}
              onChange={(event) =>
                setSelected(
                  event.target.checked
                    ? [...selected, path]
                    : selected.filter((item) => item !== path),
                )
              }
            />
            <span>
              {path.slice(editor.workspace.rootPath.length + 1)}
              <small>{reasons.join(" · ")}</small>
            </span>
          </label>
        ))}
        <div className={styles.row}>
          <Button onClick={close}>Cancel</Button>
          <Button
            variant="primary"
            disabled={!selected.length}
            onClick={() => {
              add(selected);
              close();
            }}
          >
            Attach Selected Files
          </Button>
        </div>
      </section>
    </ModalFrame>
  );
}
