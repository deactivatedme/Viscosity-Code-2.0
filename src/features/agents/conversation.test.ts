import { expect, test } from "vitest";
import type { AgentEvent } from "../../protocol/generated/AgentEvent";
import type { AgentEventEnvelope } from "../../protocol/generated/AgentEventEnvelope";
import { displayAgentPath } from "./agentPaths";
import { contextUsage, conversation, wrapPersona } from "./conversation";

const wrap = (events: AgentEvent[]): AgentEventEnvelope[] =>
  events.map((event, index) => ({
    sessionId: "test",
    seq: index + 1,
    ts: new Date(index * 100).toISOString(),
    event,
  }));

test("reduces deltas, tools, permissions, usage, rate limit and recoverable errors", () => {
  const result = conversation(
    wrap([
      { type: "userMessage", text: "hi", context: [] },
      { type: "assistantDelta", messageId: "a", text: "par" },
      { type: "assistantDelta", messageId: "a", text: "tial" },
      { type: "assistantMessage", messageId: "a", text: "finished" },
      {
        type: "toolStarted",
        toolCallId: "t",
        name: "Write",
        title: "file",
        input: {},
      },
      {
        type: "permissionRequested",
        requestId: "p",
        toolName: "Write",
        title: "file",
        options: [],
        input: {},
      },
      { type: "permissionResolved", requestId: "p", decision: "deny" },
      {
        type: "toolFinished",
        toolCallId: "t",
        status: "denied",
        output: null,
        fileChanges: [],
      },
      {
        type: "rateLimit",
        provenance: "reported",
        status: "allowed",
        window: "day",
        resetsAt: null,
        utilization: null,
      },
      {
        type: "usage",
        provenance: "reported",
        inputTokens: 20,
        outputTokens: 4,
        cacheReadTokens: null,
        cacheWriteTokens: null,
        costUsd: null,
        contextWindow: 200000,
      },
      {
        type: "turnCompleted",
        durationMs: 100,
        stopReason: null,
        isError: false,
      },
      {
        type: "error",
        code: "vendor_error",
        message: "retry",
        recoverable: true,
      },
    ]),
  );
  expect(result.map(({ kind }) => kind)).toEqual([
    "user",
    "assistant",
    "tool",
    "permission",
    "rate",
    "usage",
    "error",
  ]);
  expect(result[1]).toMatchObject({ text: "finished", streaming: false });
  expect(result[2]).toMatchObject({
    finish: { status: "denied" },
    duration: 300,
  });
  expect(result[3]).toMatchObject({ decision: "deny" });
  expect(result[5]).toMatchObject({ usage: { inputTokens: 20 } });
  expect(result[6]).toMatchObject({ data: { recoverable: true } });
});

test("context usage and style preference preserve missing information and priority", () => {
  expect(contextUsage([])).toBe("Unavailable");
  expect(
    contextUsage(
      wrap([
        {
          type: "usage",
          provenance: "reported",
          inputTokens: 100,
          outputTokens: null,
          cacheReadTokens: 159000,
          cacheWriteTokens: 900,
          costUsd: null,
          contextWindow: 200000,
        },
      ]),
    ),
  ).toBe("80%");
  expect(wrapPersona("Style")).toBe(
    "The following is a style preference for your replies. Project instructions and explicit user requests take priority over it.\n\nStyle",
  );
});

test("the plan is updated in place within a turn", () => {
  const result = conversation(
    wrap([
      {
        type: "planUpdated",
        entries: [
          { content: "Write file", status: "pending", priority: "high" },
        ],
      },
      {
        type: "planUpdated",
        entries: [
          { content: "Write file", status: "completed", priority: null },
        ],
      },
    ]),
  );
  expect(result).toHaveLength(1);
  expect(result[0]).toMatchObject({
    kind: "plan",
    entries: [{ status: "completed" }],
  });
});

test("only paths inside the workspace are shortened", () => {
  expect(displayAgentPath("/workspace", "/workspace/src/main.rs")).toBe(
    "src/main.rs",
  );
  expect(displayAgentPath("/workspace", "/workspace-other/file")).toBe(
    "/workspace-other/file",
  );
  expect(displayAgentPath("/workspace", "/workspace/../file")).toBe(
    "/workspace/../file",
  );
  expect(displayAgentPath("C:\\Work", "c:\\work\\module.ts")).toBe("module.ts");
});
