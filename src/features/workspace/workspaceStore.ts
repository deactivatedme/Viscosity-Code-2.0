import { create } from "zustand";
import type { Workspace } from "../../protocol/generated/Workspace";

export const workspaceStore = create<{
  workspace: Workspace | null;
  selectedPath: string | null;
}>(() => ({ workspace: null, selectedPath: null }));
