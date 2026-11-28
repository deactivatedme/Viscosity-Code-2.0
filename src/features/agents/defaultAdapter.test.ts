import { expect, test } from "vitest";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import { arenaDefaults, defaultAdapter } from "./defaultAdapter";

function adapter(id: string, installed = true): AgentAdapterInfo {
  return {
    descriptor: {
      id,
      name: id,
      kind: id.endsWith("-acp") ? "acp" : "native-cli",
      permissionModes: [],
      defaultMode: "",
      modelSuggestions: [],
      capabilities: {
        streaming: true,
        resume: false,
        permissionPrompts: false,
        modelSelection: false,
        personaInjection: "none",
      },
    },
    status: {
      installed,
      executablePath: null,
      version: null,
      auth: { state: "unknown", method: null, plan: null },
      problems: [],
    },
  };
}

test.each(["claude-code", "codex"])(
  "defaults resolve both preference and installation for %s",
  (native) => {
    const acp = native === "claude-code" ? "claude-acp" : "codex-acp";
    for (const installed of [true, false]) {
      for (const preferAcp of [true, false]) {
        const items = [adapter(native), adapter(acp, installed)];
        expect(defaultAdapter(items, native, preferAcp)?.descriptor.id).toBe(
          preferAcp && installed ? acp : native,
        );
        expect(
          defaultAdapter(items, native, preferAcp, native)?.descriptor.id,
        ).toBe(native);
        expect(
          defaultAdapter(items, native, preferAcp, acp)?.descriptor.id,
        ).toBe(acp);
      }
    }
  },
);
test("unset starts with Claude and Arena prefers distinct tool families", () => {
  const items = ["claude-code", "codex", "claude-acp", "codex-acp"].map((id) =>
    adapter(id),
  );
  expect(defaultAdapter(items, "", true)?.descriptor.id).toBe("claude-acp");
  expect(defaultAdapter(items, "codex-acp", false)?.descriptor.id).toBe(
    "codex-acp",
  );
  expect(
    arenaDefaults(items, "", true)
      .slice(0, 2)
      .map(({ descriptor }) => descriptor.id),
  ).toEqual(["claude-acp", "codex-acp"]);
  expect(
    arenaDefaults(items, "codex", true)
      .slice(0, 2)
      .map(({ descriptor }) => descriptor.id),
  ).toEqual(["codex-acp", "claude-acp"]);
});
