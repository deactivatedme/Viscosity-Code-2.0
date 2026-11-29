// Connects an editor session to Codeshare: while this workspace is shared (as owner) or
// joined (as guest), text documents are bound to the host's shared documents.
import { editorStore } from "../editor/documents";
import type { EditorSession } from "../editor/EditorSession";
import { describeTab } from "../editor/tabs";
import { activeGroup } from "../editor/groups";
import { showError } from "../../shell/toasts";
import { allowed, codeshareStore } from "./store";

let linked: EditorSession | null = null;

/** Opens the file a participant has open, at their cursor when it is known. */
export function jumpToParticipant(id: string) {
  const session = linked;
  const participant = codeshareStore
    .getState()
    .participants.find((item) => item.id === id);
  const path = participant?.openFile;
  if (!session || !path || !session.contains(path)) return false;
  const position = session.collaboration?.cursorOf(path, id);
  if (position)
    session.revealMatch(
      path,
      position.lineNumber,
      position.column,
      position.column,
      true,
    );
  else session.open(path);
  return true;
}

export function linkCodeshare(session: EditorSession) {
  linked = session;
  let active: string | null = null;
  let loading = false;
  let alive = true;
  let reported: string | null | undefined;
  let reportTimer: ReturnType<typeof setTimeout> | undefined;

  const key = () => {
    const { role, me, share, root, lost } = codeshareStore.getState();
    if (!role || !me || lost) return null;
    if (role === "owner" && share?.workspaceId !== session.workspace.id)
      return null;
    if (role === "guest" && root !== session.workspace.rootPath) return null;
    return `${role}:${me.id}:${share?.shareId ?? root}`;
  };

  const sync = () => {
    const next = key();
    if (next === active || loading) return;
    if (!next) {
      active = null;
      session.setCollab(null);
      return;
    }
    loading = true;
    void import("./collab")
      .then(({ CollabDocuments }) => {
        loading = false;
        const state = codeshareStore.getState();
        if (!alive || key() !== next || !state.controller || !state.me) {
          sync();
          return;
        }
        active = next;
        session.setCollab(
          new CollabDocuments(
            state.controller.host,
            { id: state.me.id, name: state.me.name, colour: state.me.colour },
            () => allowed("edit"),
            (path, patch) => session.applyCollabPatch(path, patch),
            (path) => !!session.ready(path)?.dirty,
          ),
        );
        reported = undefined;
        report();
      })
      .catch((error: unknown) => {
        loading = false;
        showError(error);
      });
  };

  // Presence: which file this participant has open.
  const report = () => {
    clearTimeout(reportTimer);
    reportTimer = setTimeout(() => {
      const controller = codeshareStore.getState().controller;
      if (!active || !controller) return;
      const tab = activeGroup(editorStore.getState().layout).activePath;
      const path = tab ? describeTab(tab).path : null;
      const file = path && session.contains(path) ? path : null;
      if (file === reported) return;
      reported = file;
      void controller.openFile(file).catch(() => {});
    }, 150);
  };

  const stopStore = codeshareStore.subscribe((state, previous) => {
    if (
      state.role !== previous.role ||
      state.me?.id !== previous.me?.id ||
      state.share?.shareId !== previous.share?.shareId ||
      state.root !== previous.root ||
      state.lost !== previous.lost ||
      state.controller !== previous.controller
    )
      sync();
    if (state.me?.permissions?.edit !== previous.me?.permissions?.edit)
      session.refreshCollabReadOnly();
  });
  const stopLayout = editorStore.subscribe((state, previous) => {
    if (state.layout !== previous.layout) report();
  });
  sync();
  return () => {
    if (linked === session) linked = null;
    alive = false;
    clearTimeout(reportTimer);
    stopStore();
    stopLayout();
    session.setCollab(null);
  };
}
