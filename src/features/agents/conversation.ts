import type { AgentEventEnvelope } from "../../protocol/generated/AgentEventEnvelope";
import type { AgentEvent as Event } from "../../protocol/generated/AgentEvent";

type Of<K extends Event["type"]> = Extract<Event, { type: K }>;
type Base = { key: string; ts: string };
export type Item =
  | (Base & { kind: "user"; data: Of<"userMessage"> })
  | (Base & { kind: "assistant"; text: string; streaming: boolean })
  | (Base & { kind: "thinking"; text: string | null })
  | (Base & {
      kind: "tool";
      id: string;
      start?: Of<"toolStarted">;
      finish?: Of<"toolFinished">;
      duration?: number;
    })
  | (Base & {
      kind: "permission";
      request: Of<"permissionRequested">;
      decision?: "allow" | "deny";
      /** `host`: nobody answered; the host closed the request when its turn ended. */
      resolvedBy?: string;
    })
  | (Base & {
      kind: "usage";
      usage?: Of<"usage">;
      complete: Of<"turnCompleted">;
      diagnostics: number;
      turnSeq: number | null;
      fileChanges: boolean;
    })
  | (Base & { kind: "plan"; entries: Of<"planUpdated">["entries"] })
  | (Base & { kind: "rate"; data: Of<"rateLimit"> })
  | (Base & { kind: "error"; data: Of<"error"> })
  | (Base & {
      kind: "review";
      data: Of<"reviewCompleted"> | Of<"reviewFailed">;
    });

export function conversation(events: readonly AgentEventEnvelope[]) {
  const items: Item[] = [];
  const messages = new Map<string, Extract<Item, { kind: "assistant" }>>();
  const tools = new Map<string, Extract<Item, { kind: "tool" }>>();
  const permissions = new Map<string, Extract<Item, { kind: "permission" }>>();
  let plan: Extract<Item, { kind: "plan" }> | undefined;
  let usage: Of<"usage"> | undefined;
  let diagnostics = 0;
  let turnSeq: number | null = null;
  let fileChanges = false;
  for (const [index, entry] of events.entries()) {
    const event = entry.event;
    const base = {
      key: entry.seq?.toString() ?? `delta-${index}`,
      ts: entry.ts,
    };
    switch (event.type) {
      case "userMessage":
        messages.clear();
        tools.clear();
        permissions.clear();
        plan = undefined;
        usage = undefined;
        diagnostics = 0;
        turnSeq = entry.seq;
        fileChanges = false;
        items.push({ ...base, kind: "user", data: event });
        break;
      case "assistantDelta":
      case "assistantMessage": {
        let item = messages.get(event.messageId);
        if (!item) {
          item = { ...base, kind: "assistant", text: "", streaming: true };
          messages.set(event.messageId, item);
          items.push(item);
        }
        item.text =
          event.type === "assistantDelta" ? item.text + event.text : event.text;
        item.streaming = event.type === "assistantDelta";
        break;
      }
      case "thinking":
        items.push({ ...base, kind: "thinking", text: event.text });
        break;
      case "toolStarted": {
        const item = {
          ...base,
          kind: "tool" as const,
          id: event.toolCallId,
          start: event,
        };
        tools.set(event.toolCallId, item);
        items.push(item);
        break;
      }
      case "toolFinished": {
        fileChanges ||= event.fileChanges.length > 0;
        const item = tools.get(event.toolCallId);
        if (item) {
          item.finish = event;
          item.duration = Math.max(
            0,
            Date.parse(entry.ts) - Date.parse(item.ts),
          );
        } else
          items.push({
            ...base,
            kind: "tool",
            id: event.toolCallId,
            finish: event,
          });
        break;
      }
      case "permissionRequested": {
        const item = { ...base, kind: "permission" as const, request: event };
        permissions.set(event.requestId, item);
        items.push(item);
        break;
      }
      case "permissionResolved": {
        const item = permissions.get(event.requestId);
        if (item) {
          item.decision = event.decision;
          item.resolvedBy = event.resolvedBy;
        }
        break;
      }
      case "planUpdated":
        if (plan) plan.entries = event.entries;
        else {
          plan = { ...base, kind: "plan", entries: event.entries };
          items.push(plan);
        }
        break;
      case "usage":
        usage = event;
        break;
      case "rateLimit":
        items.push({ ...base, kind: "rate", data: event });
        break;
      case "diagnostic":
        diagnostics++;
        break;
      case "turnCompleted":
        items.push({
          ...base,
          kind: "usage",
          usage,
          complete: event,
          diagnostics,
          turnSeq,
          fileChanges,
        });
        usage = undefined;
        diagnostics = 0;
        break;
      case "reviewCompleted":
      case "reviewFailed": {
        const after = items.findLastIndex(
          (item) =>
            (item.kind === "usage" && item.turnSeq === event.turnSeq) ||
            (item.kind === "review" && item.data.turnSeq === event.turnSeq),
        );
        const card = { ...base, kind: "review" as const, data: event };
        if (after < 0) items.push(card);
        else items.splice(after + 1, 0, card);
        break;
      }
      case "error":
        items.push({ ...base, kind: "error", data: event });
        break;
      default:
        break;
    }
  }
  return items;
}

export function contextUsage(events: readonly AgentEventEnvelope[]) {
  const data = [...events]
    .reverse()
    .find(({ event }) => event.type === "usage")?.event;
  if (
    data?.type !== "usage" ||
    data.inputTokens === null ||
    !data.contextWindow
  )
    return "Unavailable";
  const tokens =
    data.inputTokens +
    (data.inputTokensIncludeCache
      ? 0
      : (data.cacheReadTokens ?? 0) + (data.cacheWriteTokens ?? 0));
  return `${Math.round((tokens / data.contextWindow) * 100)}%`;
}

export function wrapPersona(instructions: string) {
  return (
    "The following is a style preference for your replies. Project instructions and explicit user requests take priority over it.\n\n" +
    instructions
  );
}
