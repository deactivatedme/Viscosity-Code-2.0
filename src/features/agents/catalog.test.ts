import { expect, test } from "vitest";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import { capabilityLabels } from "./sessionFacts";
import type { CapabilityManifest } from "../../protocol/generated/CapabilityManifest";
import {
  availability,
  groupAgents,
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
        manifest: Object.fromEntries(
          Object.keys(capabilityLabels).map((key) => [key, "supported"]),
        ) as CapabilityManifest,
      },
    },
    status: {
      installed: true,
      executablePath: null,
      version: null,
      auth: { state: "unknown", method: null, plan: null },
      problems: [],
      installHint: null,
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
      info("claude-acp", {
        installed: false,
        installHint: { kind: "npm_package", package: pkg, nodeRequired: false },
      }),
    ),
  ).toMatchObject({ kind: "install", packageName: pkg });
  expect(
    availability(
      info(
        "claude-acp",
        {
          installed: false,
          installHint: {
            kind: "npm_package",
            package: pkg,
            nodeRequired: true,
          },
        },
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

test("picker lists signed-in agents first and collapses missing ones", () => {
  const signedIn = {
    auth: { state: "authenticated" as const, method: null, plan: null },
  };
  const items = [
    info("a-acp", { installed: false }),
    info("b-acp"),
    info("c-acp", signedIn),
    info("d-acp", {
      auth: { state: "unauthenticated", method: null, plan: null },
    }),
    info("e-acp", { installed: false }),
  ];
  const ids = (list: AgentAdapterInfo[]) =>
    list.map(({ descriptor }) => descriptor.id);
  const grouped = groupAgents(items);
  expect(ids(grouped.usable)).toEqual(["c-acp", "b-acp", "d-acp"]);
  expect(ids(grouped.more)).toEqual(["a-acp", "e-acp"]);
  const current = groupAgents(items, "e-acp");
  expect(ids(current.usable)).toEqual(["c-acp", "b-acp", "d-acp", "e-acp"]);
  expect(ids(current.more)).toEqual(["a-acp"]);
});
