import { create } from "zustand";
import type { PtyInfo } from "../../protocol/generated/PtyInfo";
import type { TerminalLayout } from "./layout";
import { emptyLayout } from "./layout";

interface TerminalState {
  layout: TerminalLayout;
  sessions: ReadonlyMap<string, PtyInfo>;
  visible: boolean;
  mounted: boolean;
  height: number;
  renameId: string | null;
}

export const terminalStore = create<TerminalState>(() => ({
  layout: emptyLayout(),
  sessions: new Map(),
  visible: false,
  mounted: false,
  height: 280,
  renameId: null,
}));
