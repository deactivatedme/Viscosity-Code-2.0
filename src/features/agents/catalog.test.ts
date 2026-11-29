import { expect, test } from "vitest";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import {
  availability,
  npmMissingProblem,
  resolveAdapterId,
  visibleAdapters,
} from "./catalog";

function info(
  id: string,
  status: Partial<AgentAdapterInfo["status"]> = {},
  npmPackage?: string,
): AgentAdapterInfo {
  return {
    descriptor: {
      id,
      name: id,
      kind: id.endsWith("-acp") ? "acp" : "native-cli",
      permissionModes: [],
      defaultMode: "",
      modelSuggestions: [],
      ...(npmPackage ? { npmPackage } : {}),
      capabilities: {
        streaming: true,
        resume: false,
        permissionPrompts: false,
        modelSelection: false,
        personaInjection: "none",
      },
    },
    status: {
      installed: true,
      executablePath: null,
      version: null,
      auth: { state: "unknown", method: null, plan: null },
      problems: [],
      ...status,
    },
  };
}

test("CLI integrations are listed only when enabled", () => {
  const items = ["claude-code", "codex", "claude-acp", "codex-acp", "x"].map(
    (id) => info(id),
  );
  expect(
    visibleAdapters(items, false).map(({ descriptor }) => descriptor.id),
  ).toEqual(["claude-acp", "codex-acp", "x"]);
  expect(visibleAdapters(items, true)).toHaveLength(5);
  expect(resolveAdapterId("claude-code", false)).toBe("claude-acp");
  expect(resolveAdapterId("codex", true)).toBe("codex");
  expect(resolveAdapterId("cursor-acp", false)).toBe("cursor-acp");
});

test("missing ACP adapters offer installation, or say Node.js is required", () => {
  const pkg = "@agentclientprotocol/claude-agent-acp";
  expect(
    availability(info("claude-acp", { installed: false }, pkg)),
  ).toMatchObject({ kind: "install", text: "Adapter not installed" });
  expect(
    availability(
      info(
        "claude-acp",
        { installed: false, problems: [npmMissingProblem] },
        pkg,
      ),
    ),
  ).toMatchObject({ kind: "needsNode" });
  expect(
    availability(
      info("cursor-acp", {
        auth: { state: "authenticated", method: null, plan: "Pro" },
      }),
    ).text,
  ).toBe("Signed in · Pro");
  expect(
    availability(
      info("cursor-acp", {
        auth: { state: "unauthenticated", method: null, plan: null },
      }),
    ).kind,
  ).toBe("signIn");
});
