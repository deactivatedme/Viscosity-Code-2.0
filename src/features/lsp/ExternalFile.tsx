import { useEffect, useRef, useState } from "react";
import { loadMonaco } from "../editor/documents";
import { languageForPath } from "../editor/EditorDocuments";
import type { EditorSession } from "../editor/EditorSession";
import styles from "./lsp.module.css";

export function ExternalFile({
  session,
  path,
}: {
  session: EditorSession;
  path: string;
}) {
  const root = useRef<HTMLDivElement>(null);
  const [error, setError] = useState<string>();
  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let live = true;
    void Promise.all([
      loadMonaco(),
      session.connection.call("fs.readFile", { path }),
    ])
      .then(([monaco, data]) => {
        if (!live || !root.current) return;
        const model = monaco.editor.createModel(
          data.content,
          languageForPath(monaco, path)?.id,
        );
        const view = monaco.editor.create(root.current, {
          model,
          readOnly: true,
          domReadOnly: true,
          automaticLayout: true,
          ariaLabel: `Read-only editor: ${path}`,
          minimap: { enabled: false },
        });
        const line = Math.min(
          session.languageLocation(path),
          model.getLineCount(),
        );
        view.setPosition({ lineNumber: line, column: 1 });
        view.revealLineInCenter(line);
        view.focus();
        cleanup = () => {
          view.dispose();
          model.dispose();
        };
      })
      .catch((error: unknown) => {
        if (live)
          setError(error instanceof Error ? error.message : String(error));
      });
    return () => {
      live = false;
      cleanup?.();
    };
  }, [session, path]);
  return (
    <>
      <p className={styles.path}>Read only · {path}</p>
      {error && <p role="alert">{error}</p>}
      <div className={styles.external} ref={root} />
    </>
  );
}
