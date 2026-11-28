import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { Select, Switch } from "../../design/primitives/settingsControls";
import { HostError } from "../../host/connection";
import { showError, showToast } from "../../shell/toasts";
import type { MemoryCategory } from "../../protocol/generated/MemoryCategory";
import type { MemoryInput } from "../../protocol/generated/MemoryInput";
import type { MemoryItem } from "../../protocol/generated/MemoryItem";
import type { EditorSession } from "../editor/EditorSession";
import { setSetting, useSetting } from "../settings/settingsStore";
import styles from "./intelligence.module.css";

const categories: Record<MemoryCategory, string> = {
  architecture_decision: "Architecture decisions",
  convention: "Conventions",
  constraint: "Constraints",
  active_task: "Active tasks",
  known_issue: "Known issues",
  implementation_decision: "Implementation decisions",
  test_command: "Test commands",
};

export function useMemory(editor: EditorSession, enabled = true) {
  const [data, setData] = useState<{ id: string; items: MemoryItem[] }>();
  useEffect(() => {
    if (!enabled) return;
    let live = true,
      ordinal = 0;
    const id = editor.workspace.id;
    const load = () => {
      const request = ++ordinal;
      void editor.connection
        .call("memory.list", { workspaceId: id })
        .then((items) => {
          if (live && request === ordinal) setData({ id, items });
        })
        .catch(showError);
    };
    const stop = editor.connection.on("memory.changed", ({ workspaceId }) => {
      if (workspaceId === id) load();
    });
    load();
    return () => {
      live = false;
      stop();
    };
  }, [editor, enabled]);
  return enabled && data?.id === editor.workspace.id ? data.items : [];
}

export function MemoryForm({
  editor,
  initial,
  suggestion,
  close,
}: {
  editor: EditorSession;
  initial?: MemoryItem;
  suggestion?: string;
  close(): void;
}) {
  const [title, setTitle] = useState(initial?.title ?? "");
  const [body, setBody] = useState(initial?.body ?? suggestion ?? "");
  const [category, setCategory] = useState<MemoryCategory>(
    initial?.category ?? "convention",
  );
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const label = initial ? "Edit memory item" : "Add memory item";
  return (
    <ModalFrame label={label} cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          if (busy || !title.trim() || !body.trim()) return;
          setBusy(true);
          void editor.connection
            .call("memory.save", {
              workspaceId: editor.workspace.id,
              id: initial?.id,
              title,
              body,
              category,
              enabled: initial?.enabled ?? true,
              source:
                initial?.source ??
                (suggestion === undefined ? "user" : "agent-suggested"),
            })
            .then(close)
            .catch((error: unknown) => setError(HostError.from(error).message))
            .finally(() => setBusy(false));
        }}
      >
        <h2>{label}</h2>
        <Select
          label="Memory category"
          options={Object.keys(categories)}
          format={(id) => categories[id as MemoryCategory]}
          value={category}
          onChange={(id) => setCategory(id as MemoryCategory)}
        />
        <TextInput
          aria-label="Memory title"
          placeholder="Title"
          value={title}
          maxLength={200}
          data-initial-focus=""
          onChange={(event) => setTitle(event.target.value)}
        />
        <textarea
          aria-label="Memory body"
          rows={7}
          placeholder="Write a decision, convention, or constraint"
          value={body}
          onChange={(event) => setBody(event.target.value)}
        />
        {error && <p role="alert">{error}</p>}
        <div className={styles.row}>
          <Button type="button" onClick={close}>
            Cancel
          </Button>
          <Button
            variant="primary"
            type="submit"
            disabled={!title.trim() || !body.trim() || busy}
          >
            Save Memory
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}

export function ProjectMemory({ editor }: { editor: EditorSession }) {
  const items = useMemory(editor);
  const attached = useSetting("agents.includeProjectMemory");
  const [edit, setEdit] = useState<false | true | MemoryItem>(false);
  const [importing, setImporting] = useState(false);
  const [path, setPath] = useState("project-memory.json");
  const [error, setError] = useState<string>();
  const workspaceId = editor.workspace.id;
  const host = editor.connection;
  const sourcePath = (file: string) =>
    editor.workspace.rootPath +
    editor.pathSeparator +
    file.replaceAll("/", editor.pathSeparator);

  async function exportItems() {
    const path = sourcePath("project-memory.json");
    const content =
      JSON.stringify(
        items.map(({ category, title, body, source, enabled }) => ({
          category,
          title,
          body,
          source,
          enabled,
        })),
        null,
        2,
      ) + "\n";
    let hash: string | undefined;
    try {
      hash = (await host.call("fs.readFile", { path })).hash;
    } catch (reason) {
      if (HostError.from(reason).code !== "not_found") throw reason;
    }
    if (
      hash &&
      (await confirm({
        title: "Replace project-memory.json?",
        body: "This will replace the existing export.",
        actions: [
          { id: "yes", label: "Replace" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      })) !== "yes"
    )
      return;
    await host.call("fs.writeFile", {
      path,
      content,
      expectedHash: hash ?? null,
    });
    editor.open(path);
    showToast("Project memory exported");
  }

  async function importItems() {
    setError(undefined);
    if (
      !path.trim() ||
      /^[/\\]|:/.test(path) ||
      path.split(/[/\\]/).includes("..")
    ) {
      setError("Enter a workspace-relative JSON file path.");
      return;
    }
    try {
      const value: unknown = JSON.parse(
        (await host.call("fs.readFile", { path: sourcePath(path.trim()) }))
          .content,
      );
      if (!Array.isArray(value))
        throw new Error("Memory export must be a JSON array.");
      const count = await host.call("memory.import", {
        workspaceId,
        items: value.map((raw: MemoryInput) => ({
          ...raw,
          id: undefined,
          workspaceId,
        })),
      });
      showToast(`Imported ${count.length} memory items`);
      setImporting(false);
    } catch (reason) {
      setError(HostError.from(reason).message);
    }
  }

  async function remove(item?: MemoryItem) {
    if (
      (await confirm({
        title: item ? `Delete ${item.title}?` : "Clear all project memory?",
        body: "The selected memory will be removed from this workspace.",
        actions: [
          { id: "delete", label: "Delete" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      })) !== "delete"
    )
      return;
    if (item) await host.call("memory.delete", { workspaceId, id: item.id });
    else await host.call("memory.clear", { workspaceId, confirm: true });
  }

  return (
    <section className={styles.page} aria-label="Project Memory">
      <h2>Project Memory</h2>
      <label className={styles.row}>
        <Switch
          label="Include project memory in agent drafts"
          checked={attached}
          onChange={(value) =>
            void setSetting(
              "agents.includeProjectMemory",
              value,
              `workspace:${workspaceId}`,
            ).catch(showError)
          }
        />
        Offer enabled items as a removable attachment in agent drafts
      </label>
      <div className={styles.row}>
        <Button variant="primary" onClick={() => setEdit(true)}>
          Add Memory
        </Button>
        <Button onClick={() => void exportItems().catch(showError)}>
          Export JSON
        </Button>
        <Button
          onClick={() => {
            setImporting(true);
            setError(undefined);
          }}
        >
          Import JSON…
        </Button>
        <Button
          disabled={!items.length}
          onClick={() => void remove().catch(showError)}
        >
          Clear All…
        </Button>
      </div>
      {Object.entries(categories).map(([category, label]) => {
        const group = items.filter((item) => item.category === category);
        return (
          !!group.length && (
            <section key={category} aria-label={label}>
              <h3>{label}</h3>
              {group.map((item) => (
                <article key={item.id} className={styles.memory}>
                  <header className={styles.row}>
                    <strong>{item.title}</strong>
                    <Switch
                      label={`Enable ${item.title}`}
                      checked={item.enabled}
                      onChange={(enabled) =>
                        void host
                          .call("memory.save", { ...item, enabled })
                          .catch(showError)
                      }
                    />
                    <Button size="sm" onClick={() => setEdit(item)}>
                      Edit
                    </Button>
                    <Button
                      size="sm"
                      onClick={() => void remove(item).catch(showError)}
                    >
                      Delete
                    </Button>
                  </header>
                  <p>{item.body}</p>
                  <small>
                    {item.source === "user" ? "User" : "Agent suggested"}
                  </small>
                </article>
              ))}
            </section>
          )
        );
      })}
      {!items.length && <p>No project memory items.</p>}
      {edit && (
        <MemoryForm
          editor={editor}
          initial={edit === true ? undefined : edit}
          close={() => setEdit(false)}
        />
      )}
      {importing && (
        <ModalFrame
          label="Import project memory"
          cancel={() => setImporting(false)}
        >
          <form
            className={styles.form}
            onSubmit={(event) => {
              event.preventDefault();
              void importItems();
            }}
          >
            <h2>Import project memory</h2>
            <TextInput
              aria-label="Memory JSON file"
              value={path}
              onChange={(event) => setPath(event.target.value)}
            />
            {error && <p role="alert">{error}</p>}
            <Button type="submit" variant="primary">
              Import
            </Button>
          </form>
        </ModalFrame>
      )}
    </section>
  );
}
