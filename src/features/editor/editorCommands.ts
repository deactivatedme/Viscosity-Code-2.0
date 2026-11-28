import { describeTab, imageMime, SETTINGS_TAB } from "./tabs";
import { getSetting } from "../settings/settingsStore";
import { pick } from "../../design/primitives/QuickPick";
import { registerCommand } from "../../shell/commands";
import type { Command } from "../../shell/commands";
import { showError } from "../../shell/toasts";
import { loadMonaco } from "./documents";
import type { EditorSession } from "./EditorSession";
import { activeGroup, cycleTabs, reopenClosed, splitRight } from "./groups";

const encodings = [
  ["utf-8", "utf-8", false],
  ["utf-8 with BOM", "utf-8", true],
  ["utf-16le", "utf-16le", true],
  ["utf-16be", "utf-16be", true],
  ["windows-1252", "windows-1252", false],
  ["iso-8859-1", "iso-8859-1", false],
  ["shift_jis", "shift_jis", false],
  ["gbk", "gbk", false],
  ["euc-kr", "euc-kr", false],
  ["big5", "big5", false],
] as const;

async function chooseEncoding(
  session: EditorSession,
  action: "reopen" | "save",
) {
  const doc = session.activeDocument;
  if (!doc) return;
  const value = await pick({
    placeholder:
      action === "reopen" ? "Reopen with Encoding" : "Save with Encoding",
    items: encodings.map(([label, encoding, hasBom]) => ({
      id: label,
      label,
      value: { encoding, hasBom },
    })),
  });
  if (!value) return;
  if (action === "reopen") await session.reload(doc.path, value.encoding);
  else await session.save(doc.path, { encoding: value });
}

export function registerEditorCommands(session: EditorSession) {
  const doc = () => !!session.activeDocument;
  const hasTab = () => !!session.activePath;
  const entries: (Omit<Command, "category"> & { category?: string })[] = [
    {
      id: "markdown.openPreview",
      title: "Open Preview",
      category: "Markdown",
      when: () => session.activeDocument?.languageId === "markdown",
      run: () => session.previewMarkdown(false),
    },
    {
      id: "markdown.openPreviewToSide",
      title: "Open Preview to the Side",
      category: "Markdown",
      when: () => session.activeDocument?.languageId === "markdown",
      run: () => session.previewMarkdown(true),
    },
    {
      id: "editor.focusBreadcrumbs",
      title: "Focus Breadcrumbs",
      when: () =>
        !!session.activePath &&
        session.activePath !== SETTINGS_TAB &&
        getSetting("editor.breadcrumbs"),
      run() {
        document
          .querySelector<HTMLElement>(
            '[data-breadcrumbs][data-active="true"] button:last-of-type',
          )
          ?.focus();
      },
    },
    {
      id: "editor.reopenAsText",
      title: "Reopen as Text",
      when: () => {
        const tab = session.activePath
          ? describeTab(session.activePath)
          : undefined;
        return tab?.kind === "image" && imageMime(tab.path) === "image/svg+xml";
      },
      run: () => session.reopenAsText(),
    },
    {
      id: "file.save",
      title: "Save",
      category: "File",
      when: doc,
      async run() {
        const active = session.activeDocument;
        if (active) await session.save(active.path);
      },
    },
    {
      id: "file.saveAll",
      title: "Save All",
      category: "File",
      when: () =>
        [...session.layout.groups].some(({ tabs }) => tabs.length > 0),
      async run() {
        for (const path of new Set(
          session.layout.groups.flatMap((group) => group.tabs),
        )) {
          const file = describeTab(path).path;
          if (session.ready(file)?.dirty && !(await session.save(file))) break;
        }
      },
    },
    {
      id: "file.revert",
      title: "Revert File",
      category: "File",
      when: doc,
      async run() {
        if (session.activeDocument)
          await session.reload(session.activeDocument.path);
      },
    },
    {
      id: "editor.closeTab",
      title: "Close Tab",
      when: hasTab,
      async run() {
        const { id, activePath } = activeGroup(session.layout);
        if (activePath) await session.close(id, activePath);
      },
    },
    {
      id: "editor.closeAllTabs",
      title: "Close All Tabs",
      when: hasTab,
      run: () => session.closeAll(),
    },
    {
      id: "editor.reopenClosedTab",
      title: "Reopen Closed Tab",
      when: () => !!session.layout.closed.length,
      run: () => session.update(reopenClosed(session.layout)),
    },
    {
      id: "editor.nextTab",
      title: "Next Tab",
      when: hasTab,
      run: () => session.update(cycleTabs(session.layout, 1)),
    },
    {
      id: "editor.previousTab",
      title: "Previous Tab",
      when: hasTab,
      run: () => session.update(cycleTabs(session.layout, -1)),
    },
    {
      id: "editor.splitRight",
      title: "Split Right",
      when: () => hasTab() && session.activePath !== SETTINGS_TAB,
      run: () =>
        session.update(splitRight(session.layout, crypto.randomUUID())),
    },
    ...[1, 2, 3].map((index): Omit<Command, "category"> => ({
      id: `editor.focusGroup${index}`,
      title: `Focus Group ${index}`,
      when: () => session.layout.groups.length >= index,
      run: () => session.focusGroup(session.layout.groups[index - 1].id),
    })),
    {
      id: "editor.format",
      title: "Format Document",
      when: doc,
      run: () => session.formatCommand(),
    },
    {
      id: "editor.gotoLine",
      title: "Go to Line",
      when: doc,
      run: () => session.goToLine(),
    },
    {
      id: "editor.changeLanguage",
      title: "Change Language",
      when: doc,
      async run() {
        const monaco = await loadMonaco();
        const items = monaco.languages
          .getLanguages()
          .map(({ id, aliases }) => ({
            id,
            label: aliases?.[0] ?? id,
            value: id,
          }))
          .sort((a, b) => a.label.localeCompare(b.label));
        const language = await pick({ placeholder: "Select Language", items });
        if (language) await session.changeLanguage(language);
      },
    },
    {
      id: "editor.changeEol",
      title: "Change End of Line Sequence",
      when: doc,
      async run() {
        const value = await pick({
          placeholder: "Select End of Line Sequence",
          items: (["lf", "crlf"] as const).map((id) => ({
            id,
            label: id.toUpperCase(),
            value: id,
          })),
        });
        if (value) session.changeEol(value);
      },
    },
    {
      id: "editor.changeIndentation",
      title: "Change Indentation",
      when: doc,
      async run() {
        const value = await pick({
          placeholder: "Select Indentation",
          items: [true, false].flatMap((spaces) =>
            Array.from({ length: 8 }, (_, index) => {
              const size = index + 1;
              const label = spaces ? `Spaces: ${size}` : `Tab Size: ${size}`;
              return { id: label, label, value: { spaces, size } };
            }),
          ),
        });
        if (value) session.changeIndentation(value.spaces, value.size);
      },
    },
    {
      id: "editor.reopenWithEncoding",
      title: "Reopen with Encoding",
      when: doc,
      run: () => chooseEncoding(session, "reopen"),
    },
    {
      id: "editor.saveWithEncoding",
      title: "Save with Encoding",
      when: doc,
      run: () => chooseEncoding(session, "save"),
    },
    {
      id: "editor.changeEncoding",
      title: "Change Encoding",
      when: doc,
      async run() {
        const action = await pick({
          placeholder: "Select Encoding Action",
          items: [
            { id: "reopen", label: "Reopen with Encoding", value: "reopen" },
            { id: "save", label: "Save with Encoding", value: "save" },
          ] satisfies { id: string; label: string; value: "reopen" | "save" }[],
        });
        if (action) await chooseEncoding(session, action);
      },
    },
  ];
  const stops = entries.map((entry) =>
    registerCommand({
      ...entry,
      category: entry.category ?? "Editor",
      async run() {
        try {
          await entry.run();
        } catch (error) {
          showError(error);
        }
      },
    }),
  );
  return () => stops.forEach((stop) => stop());
}
