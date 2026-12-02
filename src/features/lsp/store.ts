import { create } from "zustand";
import type { LspServer } from "../../protocol/generated/LspServer";
import type { LspDiagnostic } from "../../protocol/generated/LspDiagnostic";

export interface Problem extends LspDiagnostic {
  path: string;
}

export interface SymbolEntry {
  name: string;
  range: LspDiagnostic["range"];
  selectionRange: LspDiagnostic["range"];
  kind: number;
  children?: SymbolEntry[];
}

export const lspStore = create<{
  servers: LspServer[];
  diagnostics: Record<string, Problem[]>;
  markers: Record<string, Problem[]>;
  symbols: Record<string, SymbolEntry[]>;
  panel: "problems" | "output" | "tests" | null;
  channel: string;
  output: Record<string, string>;
}>(() => ({
  servers: [],
  diagnostics: {},
  markers: {},
  symbols: {},
  panel: null,
  channel: "Tasks",
  output: { Tasks: "" },
}));

export function appendOutput(channel: string, value: string) {
  lspStore.setState(({ output }) => ({
    output: {
      ...output,
      [channel]: (output[channel] ?? "").concat(value).slice(-256 * 1024),
    },
  }));
}

export function showOutput(channel: string) {
  lspStore.setState(({ output }) => ({
    panel: "output",
    channel,
    output: channel in output ? output : { ...output, [channel]: "" },
  }));
}

export function problems(state: ReturnType<typeof lspStore.getState>) {
  return [
    ...Object.values(state.diagnostics).flat(),
    ...Object.values(state.markers).flat(),
  ];
}
