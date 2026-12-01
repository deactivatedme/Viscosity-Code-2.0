// Co-editing in the UI: each shared text document is a Yjs document bound to its Monaco
// model, synchronised with the host through `collab.*`. Loaded only while a share is
// active; outside a share the editor does not import this module.
import * as Y from "yjs";
import { MonacoBinding } from "y-monaco";
import {
  Awareness,
  applyAwarenessUpdate,
  encodeAwarenessUpdate,
  removeAwarenessStates,
} from "y-protocols/awareness";
import type { editor, IDisposable } from "monaco-editor";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import type { ReadyDocument } from "../editor/documents";
import { loadMonaco } from "../editor/documents";
import { showError } from "../../shell/toasts";
import type { CollabHook, CollabPatch, Identity } from "./collabHook";
import { RemoteCursors } from "./presence";
import { codeshareStore } from "./store";

const REMOTE = Symbol("remote");
const FLUSH_MS = 16;

export function toBase64(bytes: Uint8Array) {
  let text = "";
  for (let index = 0; index < bytes.length; index += 0x8000)
    text += String.fromCharCode(...bytes.subarray(index, index + 0x8000));
  return btoa(text);
}
export function fromBase64(text: string) {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++)
    bytes[index] = binary.charCodeAt(index);
  return bytes;
}

/** Replaces `ytext` with `next` as one minimal edit (common prefix and suffix kept). */
function replaceText(ytext: Y.Text, next: string) {
  const current = ytext.toString();
  if (current === next) return;
  let start = 0;
  while (
    start < current.length &&
    start < next.length &&
    current[start] === next[start]
  )
    start++;
  let end = 0;
  while (
    end < current.length - start &&
    end < next.length - start &&
    current[current.length - 1 - end] === next[next.length - 1 - end]
  )
    end++;
  ytext.delete(start, current.length - start - end);
  ytext.insert(start, next.slice(start, next.length - end));
}

class Bound {
  readonly doc = new Y.Doc();
  readonly text = this.doc.getText("content");
  readonly awareness = new Awareness(this.doc);
  readonly editors = new Set<editor.IStandaloneCodeEditor>();
  readonly binding: MonacoBinding;
  readonly undo: Y.UndoManager;
  /** Remote participant id → awareness client ids it used. */
  readonly clients = new Map<string, Set<number>>();
  readonly cursors: RemoteCursors;
  dirty: boolean;
  private pending: Uint8Array[] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;
  private awarenessTimer: ReturnType<typeof setTimeout> | undefined;
  private stops: (() => void)[] = [];
  closed = false;

  constructor(
    readonly owner: CollabDocuments,
    readonly path: string,
    readonly model: editor.ITextModel,
    opened: { stateB64: string; dirty: boolean },
    monaco: typeof import("monaco-editor"),
  ) {
    Y.applyUpdate(this.doc, fromBase64(opened.stateB64), REMOTE);
    // The shared text uses \n; the file's line ending is restored on save.
    model.setEOL(monaco.editor.EndOfLineSequence.LF);
    const local = model.getValue();
    this.binding = new MonacoBinding(this.text, model, this.editors, null);
    this.undo = new Y.UndoManager(this.text, {
      trackedOrigins: new Set([this.binding]),
    });
    const push = owner.pushLocal(path, local, opened.dirty);
    if (push)
      this.doc.transact(() => replaceText(this.text, local), this.binding);
    this.dirty = opened.dirty || (push && this.text.toString() !== "");
    const onUpdate = (update: Uint8Array, origin: unknown) => {
      if (origin === REMOTE || this.closed) return;
      this.pending.push(update);
      this.timer ??= setTimeout(() => this.flush(), FLUSH_MS);
    };
    this.doc.on("update", onUpdate);
    this.stops.push(() => this.doc.off("update", onUpdate));
    this.awareness.setLocalState({
      user: {
        id: owner.me.id,
        name: owner.me.name,
        colour: owner.me.colour,
      },
    });
    const onAwareness = (
      { added, updated, removed }: Record<string, number[]>,
      origin: unknown,
    ) => {
      if (origin === REMOTE || this.closed) return;
      const changed = [...added, ...updated, ...removed];
      if (!changed.includes(this.doc.clientID)) return;
      clearTimeout(this.awarenessTimer);
      this.awarenessTimer = setTimeout(() => this.sendAwareness(), 30);
    };
    this.awareness.on("update", onAwareness);
    this.stops.push(() => this.awareness.off("update", onAwareness));
    this.cursors = new RemoteCursors(monaco, this.awareness, this.text, model);
    this.sendAwareness();
  }

  private flush() {
    this.timer = undefined;
    if (!this.pending.length || this.closed) return;
    const update = Y.mergeUpdates(this.pending);
    this.pending = [];
    void this.owner.host
      .call("collab.update", { path: this.path, updateB64: toBase64(update) })
      .then(({ dirty }) => this.setDirty(dirty))
      .catch((error: unknown) => this.owner.failed(this.path, error));
  }

  sendAwareness() {
    if (this.closed) return;
    const update = encodeAwarenessUpdate(this.awareness, [this.doc.clientID]);
    void this.owner.host
      .call("collab.awareness", {
        path: this.path,
        stateB64: toBase64(update),
      })
      .catch(() => {});
  }

  setDirty(dirty: boolean) {
    if (dirty === this.dirty) return;
    this.dirty = dirty;
    this.owner.patch(this.path, { dirty });
  }

  remoteUpdate(updateB64: string, dirty: boolean) {
    Y.applyUpdate(this.doc, fromBase64(updateB64), REMOTE);
    this.setDirty(dirty);
  }

  remoteAwareness(origin: string, stateB64: string) {
    const before = new Set(this.awareness.getStates().keys());
    applyAwarenessUpdate(this.awareness, fromBase64(stateB64), REMOTE);
    const ids = this.clients.get(origin) ?? new Set<number>();
    for (const id of this.awareness.getStates().keys())
      if (!before.has(id) && id !== this.doc.clientID) ids.add(id);
    for (const id of [...ids])
      if (!this.awareness.getStates().has(id)) ids.delete(id);
    this.clients.set(origin, ids);
  }

  participantLeft(origin: string) {
    const ids = this.clients.get(origin);
    if (ids?.size) removeAwarenessStates(this.awareness, [...ids], REMOTE);
    this.clients.delete(origin);
  }

  /** Sends pending edits now; requests on one path are ordered by the host. */
  flushNow() {
    clearTimeout(this.timer);
    this.flush();
  }

  /** Text index of a participant's cursor head, if known. */
  cursorOf(origin: string): number | null {
    for (const id of this.clients.get(origin) ?? []) {
      const state = this.awareness.getStates().get(id) as
        { selection?: { head?: unknown } } | undefined;
      const head = state?.selection?.head;
      if (!head) continue;
      const absolute = Y.createAbsolutePositionFromRelativePosition(
        Y.createRelativePositionFromJSON(head),
        this.doc,
      );
      if (absolute) return absolute.index;
    }
    return null;
  }

  viewBound(
    view: editor.IStandaloneCodeEditor,
    monaco: typeof import("monaco-editor"),
  ) {
    this.editors.add(view);
    const disposables: IDisposable[] = [
      view.onDidChangeCursorSelection(() => {
        if (view.getModel() !== this.model) return;
        const selection = view.getSelection();
        if (!selection) return;
        let anchor = this.model.getOffsetAt(selection.getStartPosition());
        let head = this.model.getOffsetAt(selection.getEndPosition());
        if (selection.getDirection() === monaco.SelectionDirection.RTL)
          [anchor, head] = [head, anchor];
        this.awareness.setLocalStateField("selection", {
          anchor: Y.createRelativePositionFromTypeIndex(this.text, anchor),
          head: Y.createRelativePositionFromTypeIndex(this.text, head),
        });
      }),
    ];
    const node = view.getDomNode();
    // Undo and redo are per user: only this participant's own edits.
    const keys = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
      const key = event.key.toLowerCase();
      const redo =
        (key === "z" && event.shiftKey) || (key === "y" && !event.shiftKey);
      if (key !== "z" && !redo) return;
      event.preventDefault();
      event.stopPropagation();
      if (!this.owner.canEdit()) return;
      if (redo) this.undo.redo();
      else this.undo.undo();
    };
    node?.addEventListener("keydown", keys, true);
    const stopCursors = this.cursors.attach(view);
    return () => {
      node?.removeEventListener("keydown", keys, true);
      disposables.forEach((item) => item.dispose());
      stopCursors();
      this.editors.delete(view);
    };
  }

  dispose() {
    if (this.closed) return;
    clearTimeout(this.timer);
    this.flush();
    this.closed = true;
    clearTimeout(this.awarenessTimer);
    this.stops.forEach((stop) => stop());
    this.cursors.dispose();
    this.binding.destroy();
    this.undo.destroy();
    this.awareness.destroy();
    this.doc.destroy();
  }
}

const notices = new WeakMap<editor.IStandaloneCodeEditor, ReadOnlyNotice>();

/** A guest without `edit` sees the shared document read-only, with the reason. */
class ReadOnlyNotice implements editor.IOverlayWidget {
  private readonly node = document.createElement("div");
  private shown = false;

  static of(view: editor.IStandaloneCodeEditor) {
    return notices.get(view);
  }

  constructor(
    private readonly view: editor.IStandaloneCodeEditor,
    private readonly monaco: typeof import("monaco-editor"),
  ) {
    this.node.className = "vc-collab-readonly";
    this.node.setAttribute("role", "status");
    notices.set(view, this);
  }
  getId() {
    return "vc.collab.readOnly";
  }
  getDomNode() {
    return this.node;
  }
  getPosition() {
    return {
      preference:
        this.monaco.editor.OverlayWidgetPositionPreference.TOP_RIGHT_CORNER,
    };
  }
  update(canEdit: boolean) {
    const host = codeshareStore.getState().hostName ?? "The host";
    const message = `Read-only: ${host} has not given you the edit permission.`;
    this.node.textContent = message;
    this.view.updateOptions({
      readOnly: !canEdit,
      readOnlyMessage: { value: message },
    });
    if (!canEdit && !this.shown) this.view.addOverlayWidget(this);
    if (canEdit && this.shown) this.view.removeOverlayWidget(this);
    this.shown = !canEdit;
  }
  dispose() {
    if (this.shown) this.view.removeOverlayWidget(this);
    this.shown = false;
    this.view.updateOptions({ readOnly: false });
    if (notices.get(this.view) === this) notices.delete(this.view);
  }
}

/** All shared documents of one editor session. */
export class CollabDocuments implements CollabHook {
  private bound = new Map<string, Bound>();
  private opening = new Map<string, Promise<void>>();
  private views = new Map<editor.IStandaloneCodeEditor, () => void>();
  private stops: (() => void)[];
  private monaco: typeof import("monaco-editor") | undefined;

  constructor(
    readonly host: HostConnection,
    readonly me: Identity,
    readonly canEdit: () => boolean,
    private publish: (path: string, patch: CollabPatch) => void,
    private readonly hasUnsavedLocal: (path: string) => boolean,
  ) {
    this.stops = [
      host.on("collab.updated", (event) => {
        if (event.origin === me.id) return;
        this.bound.get(event.path)?.remoteUpdate(event.updateB64, event.dirty);
      }),
      host.on("collab.awareness", (event) => {
        if (event.origin === me.id) return;
        this.bound
          .get(event.path)
          ?.remoteAwareness(event.origin, event.stateB64);
      }),
      host.on("collab.saved", (event) => {
        const doc = this.bound.get(event.path);
        if (!doc) return;
        doc.dirty = false;
        this.publish(event.path, {
          dirty: false,
          diskHash: event.hash,
          external: null,
        });
      }),
      host.on("collab.externalChange", (event) => {
        if (this.bound.has(event.path))
          this.publish(event.path, { external: "modified" });
      }),
      // Updates were dropped: opening a document again returns its whole state, and
      // applying what is already known changes nothing.
      host.on("host.eventsLost", () => {
        for (const [path, doc] of this.bound)
          void host
            .call("collab.open", { path })
            .then((opened) => {
              if (this.bound.get(path) === doc)
                doc.remoteUpdate(opened.stateB64, opened.dirty);
            })
            .catch(showError);
      }),
      host.on("share.participantsChanged", (event) => {
        const present = new Set(
          event.participants
            .filter((item) => item.connected)
            .map((item) => item.id),
        );
        for (const doc of this.bound.values())
          for (const origin of [...doc.clients.keys()])
            if (!present.has(origin)) doc.participantLeft(origin);
      }),
    ];
  }

  owns(path: string) {
    return this.bound.has(path) || this.opening.has(path);
  }

  dirty(path: string) {
    return this.bound.get(path)?.dirty;
  }

  /** Whether the local model's unsaved text should replace a clean shared document. */
  pushLocal(path: string, local: string, sharedDirty: boolean) {
    return !sharedDirty && this.hasUnsavedLocal(path) && local.length > 0;
  }

  patch(path: string, patch: CollabPatch) {
    this.publish(path, patch);
  }

  failed(path: string, error: unknown) {
    const code = HostError.from(error).code;
    if (code === "permission_denied") {
      showError(error);
      return;
    }
    if (this.bound.has(path)) showError(error);
  }

  attach(doc: ReadyDocument) {
    if (this.owns(doc.path)) return;
    const task = (async () => {
      const monaco = (this.monaco ??= await loadMonaco());
      const opened = await this.host.call("collab.open", { path: doc.path });
      if (doc.model.isDisposed() || !this.opening.has(doc.path)) {
        void this.host.call("collab.close", { path: doc.path }).catch(() => {});
        return;
      }
      const bound = new Bound(this, doc.path, doc.model, opened, monaco);
      this.bound.set(doc.path, bound);
      this.publish(doc.path, {
        dirty: bound.dirty,
        diskHash: opened.hash,
        encoding: opened.encoding,
        hasBom: opened.hasBom,
        eol: opened.eol === "crlf" ? "crlf" : "lf",
        external: opened.externalChange ? "modified" : null,
        shared: true,
      });
      for (const [view] of this.views)
        if (view.getModel() === doc.model) this.bindView(view);
    })()
      .catch((error: unknown) => {
        // Files the guest may not see, or binary files, stay unshared.
        const code = HostError.from(error).code;
        if (
          code !== "not_found" &&
          code !== "binary_file" &&
          code !== "too_large"
        )
          showError(error);
      })
      .finally(() => this.opening.delete(doc.path));
    this.opening.set(doc.path, task);
  }

  detach(path: string) {
    this.opening.delete(path);
    const doc = this.bound.get(path);
    if (!doc) return;
    this.bound.delete(path);
    for (const [view, stop] of this.views)
      if (view.getModel() === doc.model) {
        stop();
        this.views.set(view, () => {});
      }
    doc.dispose();
    void this.host.call("collab.close", { path }).catch(() => {});
    this.publish(path, { shared: false });
  }

  private bindView(view: editor.IStandaloneCodeEditor) {
    const model = view.getModel();
    const doc = [...this.bound.values()].find((item) => item.model === model);
    if (!doc || !this.monaco) return;
    this.views.get(view)?.();
    const unbind = doc.viewBound(view, this.monaco);
    const notice = new ReadOnlyNotice(view, this.monaco);
    notice.update(this.canEdit());
    this.views.set(view, () => {
      notice.dispose();
      unbind();
    });
  }

  refreshReadOnly() {
    for (const view of this.views.keys())
      ReadOnlyNotice.of(view)?.update(this.canEdit());
  }

  viewBound(view: editor.IStandaloneCodeEditor) {
    this.views.set(view, () => {});
    this.bindView(view);
    const modelChange = view.onDidChangeModel(() => this.bindView(view));
    return () => {
      modelChange.dispose();
      this.views.get(view)?.();
      this.views.delete(view);
    };
  }

  async save(path: string, force = false) {
    const doc = this.bound.get(path);
    if (!doc) throw new HostError("not_found", "The document is not shared");
    doc.flushNow();
    const saved = await this.host.call("collab.save", { path, force });
    doc.dirty = false;
    return saved;
  }

  /** The text position of a participant's cursor in `path`, if they share it. */
  cursorOf(path: string, participant: string) {
    const doc = this.bound.get(path);
    if (!doc) return null;
    const index = doc.cursorOf(participant);
    return index === null ? null : doc.model.getPositionAt(index);
  }

  dispose() {
    this.stops.forEach((stop) => stop());
    for (const path of [...this.bound.keys()]) this.detach(path);
    this.opening.clear();
  }
}
