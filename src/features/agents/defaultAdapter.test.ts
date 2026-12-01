import { expect, test } from "vitest";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import { capabilityLabels } from "./sessionFacts";
import type { CapabilityManifest } from "../../protocol/generated/CapabilityManifest";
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
        manifest: Object.fromEntries(
          Object.keys(capabilityLabels).map((key) => [key, "supported"]),
        ) as CapabilityManifest,
      },
    },
    status: {
      installed,
      executablePath: null,
      version: null,
      auth: { state: "unknown", method: null, plan: null },
      problems: [],
      installHint: null,
    },
  };
}

test.each(["claude-code", "codex"])(
  "a stored CLI default resolves to ACP unless CLI integrations are shown (%s)",
  (native) => {
    const acp = native === "claude-code" ? "claude-acp" : "codex-acp";
    for (const installed of [true, false]) {
      const items = [adapter(native), adapter(acp, installed)];
      // CLI hidden: never fall back to the CLI integration, even if the adapter is missing.
      expect(defaultAdapter(items, native, false)?.descriptor.id).toBe(acp);
      // CLI shown: the stored choice is honoured.
      expect(defaultAdapter(items, native, true)?.descriptor.id).toBe(native);
      expect(defaultAdapter(items, native, false, native)?.descriptor.id).toBe(
        native,
      );
      expect(defaultAdapter(items, native, true, acp)?.descriptor.id).toBe(acp);
    }
  },
);
test("unset starts with Claude Code over ACP and Arena prefers distinct tool families", () => {
  const items = ["claude-code", "codex", "claude-acp", "codex-acp"].map((id) =>
    adapter(id),
  );
  expect(defaultAdapter(items, "", false)?.descriptor.id).toBe("claude-acp");
  expect(defaultAdapter(items, "", true)?.descriptor.id).toBe("claude-acp");
  expect(defaultAdapter(items, "codex-acp", false)?.descriptor.id).toBe(
    "codex-acp",
  );
  expect(
    arenaDefaults(items, "", false).map(({ descriptor }) => descriptor.id),
  ).toEqual(["claude-acp", "codex-acp"]);
  expect(
    arenaDefaults(items, "codex", false)
      .slice(0, 2)
      .map(({ descriptor }) => descriptor.id),
  ).toEqual(["codex-acp", "claude-acp"]);
  expect(
    arenaDefaults(items, "codex", true)
      .slice(0, 2)
      .map(({ descriptor }) => descriptor.id),
  ).toEqual(["codex", "claude-acp"]);
});

test("Cursor is optional: it is never the default unless the user chose it", () => {
  // The host lists Cursor first. Claude Code's adapter is not installed here.
  const items = [
    adapter("cursor-acp"),
    adapter("claude-acp", false),
    adapter("opencode-acp"),
    adapter("grok-acp"),
  ];
  expect(defaultAdapter(items, "", false)?.descriptor.id).toBe("opencode-acp");
  // With nothing else installed the preferred agent is offered, not Cursor.
  const onlyCursor = [adapter("cursor-acp"), adapter("claude-acp", false)];
  expect(defaultAdapter(onlyCursor, "", false)?.descriptor.id).toBe(
    "claude-acp",
  );
  expect(defaultAdapter([adapter("cursor-acp")], "", false)).toBeUndefined();
  expect(
    arenaDefaults(items, "", false).map(({ descriptor }) => descriptor.id)[0],
  ).toBe("opencode-acp");
  // The user's own choice is honoured.
  expect(defaultAdapter(items, "cursor-acp", false)?.descriptor.id).toBe(
    "cursor-acp",
  );
});
