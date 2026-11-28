import { lspStore, type SymbolEntry } from "../lsp/store";
import { editorStore } from "./documents";
import { ChevronRight } from "lucide-react";
import { Fragment, useEffect } from "react";
import { pick } from "../../design/primitives/QuickPick";
import { registerCommand, runCommand } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { useSetting } from "../settings/settingsStore";
import { breadcrumbSegments } from "./breadcrumbSegments";
import type { EditorSession } from "./EditorSession";
import styles from "./preview.module.css";

export function Breadcrumbs({
  session,
  group,
  path,
  active,
}: {
  session: EditorSession;
  group: string;
  path: string;
  active: boolean;
}) {
  const allSymbols = lspStore((state) => state.symbols[path]);
  const cursor = editorStore((state) => state.status);
  const outline: SymbolEntry[] = [];
  let level = active && cursor ? allSymbols : undefined;
  while (level && cursor) {
    const line = cursor.line - 1;
    const match = level.find(
      ({ range }) => range.start.line <= line && line <= range.end.line,
    );
    if (!match) break;
    outline.push(match);
    level = match.children;
  }
  const visible = useSetting("editor.breadcrumbs");
  const root = session.workspace.rootPath;
  const id = (index: number) => `editor.breadcrumb:${group}:${index}`;
  useEffect(() => {
    if (!visible) return;
    const segments = breadcrumbSegments(root, path);
    const stops = segments.map(({ name, directory }, index) =>
      registerCommand({
        id: `editor.breadcrumb:${group}:${index}`,
        title: name,
        category: "Editor",
        hidden: true,
        async run() {
          let folder = directory;
          try {
            for (;;) {
              const { entries } = await session.connection.call("fs.readDir", {
                path: folder,
              });
              const entry = await pick({
                placeholder: "Choose a file or folder",
                items: entries.map((item) => ({
                  id: item.path,
                  label: item.name + (item.kind === "dir" ? "/" : ""),
                  value: item,
                })),
              });
              if (!entry) return;
              if (entry.kind !== "dir") {
                session.open(entry.path, group);
                return;
              }
              folder = entry.path;
            }
          } catch (error) {
            showError(error);
          }
        },
      }),
    );
    return () => stops.forEach((stop) => stop());
  }, [session, root, path, group, visible]);
  if (!visible) return null;
  return (
    <nav
      aria-label="Breadcrumbs"
      className={styles.breadcrumbs}
      data-breadcrumbs=""
      data-active={active}
    >
      {breadcrumbSegments(root, path).map((segment, index) => (
        <Fragment key={segment.path}>
          {index > 0 && <ChevronRight size={12} aria-hidden="true" />}
          <button
            type="button"
            aria-current={segment.last ? "page" : undefined}
            onClick={() => void runCommand(id(index))}
          >
            {segment.name}
          </button>
        </Fragment>
      ))}
      {outline.map((symbol) => (
        <Fragment key={`${symbol.name}:${symbol.selectionRange.start.line}`}>
          <ChevronRight size={12} aria-hidden="true" />
          <button
            type="button"
            onClick={() => {
              const { start, end } = symbol.selectionRange;
              session.revealMatch(
                path,
                start.line + 1,
                start.character + 1,
                end.character + 1,
                true,
              );
            }}
          >
            {symbol.name}
          </button>
        </Fragment>
      ))}
    </nav>
  );
}
