// Remote cursors and selections in Monaco: each participant's colour (`--vc-collab-N`),
// with a name flag that fades two seconds after their cursor last moved.
import * as Y from "yjs";
import type { Awareness } from "y-protocols/awareness";
import type { editor } from "monaco-editor";
import "./presence.module.css";

const FLAG_MS = 2000;

interface RemoteState {
  user?: { id?: string; name?: string; colour?: number };
  selection?: { anchor?: unknown; head?: unknown };
}

function colourOf(value: unknown) {
  return typeof value === "number" && value >= 1 && value <= 4 ? value : 1;
}

class Flag implements editor.IContentWidget {
  readonly node = document.createElement("div");
  position: editor.IContentWidgetPosition | null = null;
  constructor(
    private readonly id: string,
    colour: number,
    name: string,
  ) {
    this.node.className = `vc-collab-flag vc-collab-bg-${colour}`;
    this.node.textContent = name;
    this.node.dataset.collabName = name;
  }
  getId() {
    return this.id;
  }
  getDomNode() {
    return this.node;
  }
  getPosition() {
    return this.position;
  }
}

export class RemoteCursors {
  private views = new Map<
    editor.IStandaloneCodeEditor,
    {
      decorations: editor.IEditorDecorationsCollection;
      flags: Map<number, Flag>;
    }
  >();
  private moved = new Map<number, { key: string; at: number }>();
  private timers = new Map<number, ReturnType<typeof setTimeout>>();
  private stop: () => void;

  constructor(
    private monaco: typeof import("monaco-editor"),
    private awareness: Awareness,
    private text: Y.Text,
    private model: editor.ITextModel,
  ) {
    const render = () => this.render();
    awareness.on("change", render);
    const content = model.onDidChangeContent(render);
    this.stop = () => {
      awareness.off("change", render);
      content.dispose();
    };
  }

  attach(view: editor.IStandaloneCodeEditor) {
    this.views.set(view, {
      decorations: view.createDecorationsCollection(),
      flags: new Map(),
    });
    this.render();
    return () => {
      const entry = this.views.get(view);
      if (!entry) return;
      entry.decorations.clear();
      for (const flag of entry.flags.values()) view.removeContentWidget(flag);
      this.views.delete(view);
    };
  }

  private absolute(position: unknown) {
    if (!position) return null;
    const result = Y.createAbsolutePositionFromRelativePosition(
      Y.createRelativePositionFromJSON(position),
      this.text.doc as Y.Doc,
    );
    return result && result.type === this.text ? result.index : null;
  }

  private render() {
    const { Range } = this.monaco;
    const self = this.awareness.clientID;
    const now = Date.now();
    const visible = new Map<
      number,
      {
        colour: number;
        name: string;
        anchor: number;
        head: number;
        fresh: boolean;
      }
    >();
    this.awareness.getStates().forEach((raw, client) => {
      if (client === self) return;
      const state = raw as RemoteState;
      const anchor = this.absolute(state.selection?.anchor);
      const head = this.absolute(state.selection?.head);
      if (anchor === null || head === null) return;
      const key = `${anchor}:${head}`;
      const previous = this.moved.get(client);
      if (!previous || previous.key !== key) {
        this.moved.set(client, { key, at: now });
        clearTimeout(this.timers.get(client));
        this.timers.set(
          client,
          setTimeout(() => this.render(), FLAG_MS + 20),
        );
      }
      const at = this.moved.get(client)?.at ?? now;
      visible.set(client, {
        colour: colourOf(state.user?.colour),
        name: state.user?.name?.slice(0, 40) || "Guest",
        anchor,
        head,
        fresh: now - at < FLAG_MS,
      });
    });
    for (const client of [...this.moved.keys()])
      if (!visible.has(client)) {
        this.moved.delete(client);
        clearTimeout(this.timers.get(client));
        this.timers.delete(client);
      }
    for (const [view, entry] of this.views) {
      if (view.getModel() !== this.model) {
        entry.decorations.clear();
        continue;
      }
      const decorations: editor.IModelDeltaDecoration[] = [];
      for (const [, item] of visible) {
        const start = this.model.getPositionAt(
          Math.min(item.anchor, item.head),
        );
        const end = this.model.getPositionAt(Math.max(item.anchor, item.head));
        const head = this.model.getPositionAt(item.head);
        if (item.anchor !== item.head)
          decorations.push({
            range: new Range(
              start.lineNumber,
              start.column,
              end.lineNumber,
              end.column,
            ),
            options: {
              className: `vc-collab-sel vc-collab-sel-${item.colour}`,
            },
          });
        decorations.push({
          range: new Range(
            head.lineNumber,
            head.column,
            head.lineNumber,
            head.column,
          ),
          options: {
            beforeContentClassName: `vc-collab-caret vc-collab-caret-${item.colour}`,
            stickiness: 1,
          },
        });
      }
      entry.decorations.set(decorations);
      for (const [client, flag] of entry.flags)
        if (!visible.has(client)) {
          view.removeContentWidget(flag);
          entry.flags.delete(client);
        }
      for (const [client, item] of visible) {
        let flag = entry.flags.get(client);
        if (!flag) {
          flag = new Flag(`vc.collab.flag.${client}`, item.colour, item.name);
          entry.flags.set(client, flag);
          view.addContentWidget(flag);
        }
        flag.position = {
          position: this.model.getPositionAt(item.head),
          preference: [
            this.monaco.editor.ContentWidgetPositionPreference.ABOVE,
            this.monaco.editor.ContentWidgetPositionPreference.BELOW,
          ],
        };
        flag.node.dataset.faded = String(!item.fresh);
        view.layoutContentWidget(flag);
      }
    }
  }

  dispose() {
    this.stop();
    for (const timer of this.timers.values()) clearTimeout(timer);
    for (const [view, entry] of this.views) {
      entry.decorations.clear();
      for (const flag of entry.flags.values()) view.removeContentWidget(flag);
    }
    this.views.clear();
  }
}
