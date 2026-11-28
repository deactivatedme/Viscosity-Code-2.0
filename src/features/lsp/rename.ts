import type { LspWorkspaceEdit as WorkspaceEdit } from "../../protocol/lspResults";
import { confirm } from "../../design/primitives/Dialog";
import { editorStore } from "../editor/documents";
import type { EditorSession } from "../editor/EditorSession";
import { editDocument, type TextEdit } from "./positions";

export async function applyRename(
  session: EditorSession,
  edit: WorkspaceEdit,
  toPath: (uri: string) => string,
) {
  const changes = new Map<
    string,
    { edits: TextEdit[]; version?: number | null }
  >();
  for (const [uri, edits] of Object.entries(edit.changes ?? {}))
    changes.set(toPath(uri), { edits });
  for (const change of edit.documentChanges ?? []) {
    if (!("textDocument" in change) || !Array.isArray(change.edits))
      throw new Error(
        "Language-server file operations cannot be applied as a rename.",
      );
    const path = toPath(change.textDocument.uri);
    if (changes.has(path))
      throw new Error("Language server returned multiple edits for one file.");
    changes.set(path, {
      edits: change.edits,
      version: change.textDocument.version,
    });
  }
  if (!changes.size) return;
  const host = session.connection;
  const snapshots = await Promise.all(
    [...changes].map(async ([path, change]) => {
      if (!session.contains(path))
        throw new Error(`Rename touches a file outside the workspace: ${path}`);
      const doc = editorStore.getState().documents.get(path);
      const model = doc?.loadState === "ready" ? doc.model : undefined;
      const version = model?.getVersionId();
      if (doc?.loadState === "ready" && (doc.dirty || doc.external))
        throw new Error(`Save or reload ${path} before renaming the symbol.`);
      if (
        change.version != null &&
        version !== undefined &&
        change.version !== version
      )
        throw new Error(
          `The language server used an outdated version of ${path}.`,
        );
      const disk = await host.call("fs.readFile", { path });
      if (doc?.loadState === "ready" && doc.diskHash !== disk.hash)
        throw new Error(`File changed on disk: ${path}`);
      const content = editDocument(disk.content, change.edits);
      return {
        path,
        version,
        model,
        disk,
        content,
        count: change.edits.length,
      };
    }),
  );
  const action = await confirm({
    title: "Rename symbol",
    body: snapshots
      .map(
        ({ path, count }) =>
          `${path.slice(session.workspace.rootPath.length + 1)} · ${count} ${count === 1 ? "edit" : "edits"}`,
      )
      .join("\n"),
    actions: [
      { id: "apply", label: "Apply Rename", variant: "primary" },
      { id: "cancel", label: "Cancel" },
    ],
    cancelId: "cancel",
  });
  if (action !== "apply") return;
  await Promise.all(
    snapshots.map(async ({ path, model, version, disk }) => {
      if (
        (await host.call("fs.readFile", { path })).hash !== disk.hash ||
        model?.isDisposed() ||
        model?.getVersionId() !== version
      )
        throw new Error(`File changed before rename: ${path}`);
    }),
  );

  const written: {
    item: (typeof snapshots)[number];
    result: import("../../protocol/generated/WriteFileResult").WriteFileResult;
  }[] = [];
  try {
    for (const item of snapshots) {
      const { path, disk, content } = item;
      const result = await host.call("fs.writeFile", {
        path,
        content,
        encoding: disk.encoding,
        hasBom: disk.hasBom,
        expectedHash: disk.hash,
      });
      written.push({ item, result });
    }
  } catch (error) {
    const failed = await Promise.allSettled(
      written.map(({ item: { path, disk }, result }) =>
        host.call("fs.writeFile", {
          path,
          content: disk.content,
          encoding: disk.encoding,
          hasBom: disk.hasBom,
          expectedHash: result.hash,
        }),
      ),
    );
    const unreverted = failed.flatMap((result, index) =>
      result.status === "rejected" ? [written[index].item.path] : [],
    );
    if (unreverted.length)
      throw new Error(
        `Rename conflicted and rollback could not update: ${unreverted.join(", ")}`,
        { cause: error },
      );
    throw error;
  }
  for (const { item, result } of written) {
    if (item.model?.getVersionId() === item.version)
      session.acceptLanguageEdit(item.path, item.content, result);
  }
}
