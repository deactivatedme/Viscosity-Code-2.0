// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { AgentSession } from "../../protocol/generated/AgentSession";
import type { CapabilityManifest } from "../../protocol/generated/CapabilityManifest";
import type { SessionLifecycle } from "../../protocol/generated/SessionLifecycle";
import { SessionFacts } from "./SessionDetails";
import {
  capabilityLabels,
  capabilityRows,
  environmentLabel,
  lifecycleLabels,
  lifecycleText,
  onTrust,
  shownLifecycle,
  usageNote,
} from "./sessionFacts";

afterEach(cleanup);

const manifest = {
  ...(Object.fromEntries(
    Object.keys(capabilityLabels).map((key) => [key, "supported"]),
  ) as CapabilityManifest),
  sessionResumption: "per-session",
  approvalRequests: "unsupported",
  subagents: "unsupported",
} satisfies CapabilityManifest;

const session = {
  id: "s",
  title: "Session",
  lifecycle: "completed",
  environment: "build-box",
  branch: "main",
} as AgentSession;

test("all ten lifecycle states have a label, and recovering is the client's own", () => {
  const states: SessionLifecycle[] = [
    "created",
    "connecting",
    "running",
    "waiting_for_approval",
    "paused",
    "interrupted",
    "recovering",
    "completed",
    "failed",
    "cancelled",
  ];
  expect(Object.keys(lifecycleLabels).sort()).toEqual([...states].sort());
  for (const lifecycle of states) {
    expect(lifecycleLabels[lifecycle]).toBeTruthy();
    // While this client catches up, what the host last said is not shown as current.
    expect(shownLifecycle({ lifecycle }, true)).toBe("recovering");
    expect(shownLifecycle({ lifecycle }, false)).toBe(lifecycle);
  }
});

test("a host that reports no lifecycle is shown by its status, not as Created", () => {
  const old = { status: "running" } as AgentSession;
  expect(shownLifecycle(old, false)).toBeUndefined();
  expect(lifecycleText(old, false)).toBe("Running");
  expect(lifecycleText(old, true)).toBe("Recovering");
  expect(lifecycleText({ ...old, lifecycle: "paused" }, false)).toBe("Paused");
  render(
    <SessionFacts
      session={{ ...session, lifecycle: undefined, status: "running" } as never}
      server={undefined}
      recovering={false}
      manifest={manifest}
    />,
  );
  const details = screen.getByLabelText("Session details");
  expect(details.textContent).toContain("Running");
  expect(details.textContent).not.toContain("Created");
});

test("an ACP agent that reports usage is only missing limits", () => {
  expect(usageNote(manifest)).toBe("Limits unavailable for this agent");
  expect(usageNote({ ...manifest, usageReporting: "unsupported" })).toBe(
    "Usage unavailable for this agent",
  );
  // A host that predates the manifest says nothing about usage.
  expect(usageNote(undefined)).toBe("Usage unavailable for this agent");
});

test("a reviewer in agent-managed mode is marked as accepted on trust", () => {
  const mode = (id: string) => ({
    id,
    label: id,
    description: "",
    dangerous: false,
  });
  const acp = {
    permissionModes: [mode("agent-managed")],
    defaultMode: "agent-managed",
  };
  const claude = {
    permissionModes: [mode("manual"), mode("plan")],
    defaultMode: "manual",
  };
  expect(onTrust(acp, "agent-managed")).toBe(true);
  // A shadow review: the host picks a read-only mode when the adapter has one.
  expect(onTrust(acp)).toBe(true);
  expect(onTrust(claude)).toBe(false);
  expect(onTrust(claude, "plan")).toBe(false);
  expect(onTrust(undefined)).toBe(false);
});

test("the manifest lists fifteen capabilities and an unsupported one reads Unavailable", () => {
  const rows = capabilityRows(manifest);
  expect(rows).toHaveLength(15);
  expect(rows[0].label).toBe("Authentication");
  expect(rows.at(-1)?.label).toBe("MCP support");
  const text = (key: keyof CapabilityManifest, settled?: CapabilityManifest) =>
    capabilityRows(manifest, settled).find((row) => row.key === key)?.text;
  expect(text("approvalRequests")).toBe("Unavailable");
  expect(text("cancellation")).toBe("Supported");
  expect(text("sessionResumption")).toBe("Decided when a session starts");
  // What the session settled replaces the adapter's open value.
  expect(
    text("sessionResumption", {
      ...manifest,
      sessionResumption: "unsupported",
    }),
  ).toBe("Unavailable");
  // A host that predates the manifest reports nothing rather than a guess.
  expect(capabilityRows(undefined)).toEqual([]);
});

test("the environment is Local or the server's name", () => {
  expect(environmentLabel(session, undefined)).toBe("Local · build-box");
  expect(environmentLabel(session, "Staging")).toBe("Staging · build-box");
  expect(environmentLabel({}, undefined)).toBe("Local");
});

test("the session header shows the state, the checkout, the error and unavailable capabilities", () => {
  render(
    <SessionFacts
      session={{
        ...session,
        lifecycle: "failed",
        worktree: "/work/side",
        task: "Fix the parser",
        lastError: "Grok Build is not signed in. Sign in with its own CLI.",
      }}
      server={undefined}
      recovering={false}
      manifest={manifest}
    />,
  );
  const details = screen.getByLabelText("Session details");
  expect(details.textContent).toContain("Failed");
  expect(details.textContent).toContain("Local · build-box");
  expect(details.textContent).toContain("main · worktree /work/side");
  expect(details.textContent).toContain("Fix the parser");
  expect(details.textContent).toContain(
    "Last error: Grok Build is not signed in. Sign in with its own CLI.",
  );
  fireEvent.click(
    screen.getByRole("button", { name: "Capabilities · 2 unavailable" }),
  );
  const row = (label: string) =>
    screen.getByText(label).parentElement?.textContent;
  expect(row("Approval requests")).toBe("Approval requestsUnavailable");
  expect(row("Subagents")).toBe("SubagentsUnavailable");
  expect(row("Cancellation")).toBe("CancellationSupported");
});

test("a session without an observed branch says so, and recovering replaces the state", () => {
  render(
    <SessionFacts
      session={{ ...session, branch: undefined }}
      server="Staging"
      recovering
      manifest={undefined}
    />,
  );
  const details = screen.getByLabelText("Session details");
  expect(details.textContent).toContain("Recovering");
  expect(details.textContent).not.toContain("Completed");
  expect(details.textContent).toContain("Branch unavailable");
  expect(details.textContent).toContain("Staging · build-box");
});
