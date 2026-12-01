import { expect, test } from "vitest";
import type { AgentEvent } from "../../protocol/generated/AgentEvent";
import type { AgentEventEnvelope } from "../../protocol/generated/AgentEventEnvelope";
import { conversation } from "./conversation";
import { lastSeq, mergeEvents } from "./eventLog";

const entry = (seq: number | null, event: AgentEvent): AgentEventEnvelope => ({
  sessionId: "s",
  seq,
  ts: "2026-01-01T00:00:00Z",
  event,
});
const user = (seq: number, text: string) =>
  entry(seq, { type: "userMessage", text, context: [] });
const delta = (messageId: string, text: string) =>
  entry(null, { type: "assistantDelta", messageId, text });
const message = (seq: number, messageId: string, text: string) =>
  entry(seq, { type: "assistantMessage", messageId, text });
const texts = (events: AgentEventEnvelope[]) =>
  conversation(events).flatMap((item) =>
    item.kind === "assistant" ? [item.text] : [],
  );

test("merging the page that is already shown changes nothing", () => {
  const shown = [user(1, "hi"), delta("m1", "Hel"), delta("m1", "lo")];
  expect(mergeEvents(shown, [user(1, "hi")])).toBe(shown);
  expect(mergeEvents(shown, [])).toBe(shown);
});

test("re-selecting a finished streamed turn does not repeat its text", () => {
  // Live: the deltas arrived, then the persisted final message.
  const live = [
    user(1, "hi"),
    delta("m1", "Hel"),
    delta("m1", "lo"),
    message(2, "m1", "Hello"),
    user(3, "again"),
    delta("m2", "Wor"),
    message(4, "m2", "World"),
  ];
  const page = [
    user(1, "hi"),
    message(2, "m1", "Hello"),
    user(3, "again"),
    message(4, "m2", "World"),
  ];
  const merged = mergeEvents(mergeEvents(live, page), page);
  expect(merged).toBe(live);
  expect(texts(merged)).toEqual(["Hello", "World"]);
  expect(
    conversation(merged).every(
      (item) => item.kind !== "assistant" || !item.streaming,
    ),
  ).toBe(true);
});

test("events fetched after a loss replace the deltas of messages they complete", () => {
  // The final message and the next turn were dropped by the transport.
  const shown = [user(1, "hi"), delta("m1", "Hel"), delta("m1", "lo")];
  const caughtUp = mergeEvents(shown, [
    message(2, "m1", "Hello"),
    user(3, "again"),
    message(4, "m2", "World"),
  ]);
  expect(caughtUp.map(({ seq }) => seq)).toEqual([1, 2, 3, 4]);
  expect(texts(caughtUp)).toEqual(["Hello", "World"]);
  // A message that is still streaming keeps its deltas, after the event they followed.
  const streaming = mergeEvents(
    [user(3, "again"), delta("m2", "Wor")],
    [user(1, "hi"), message(2, "m1", "Hello")],
  );
  expect(streaming.map(({ seq }) => seq)).toEqual([1, 2, 3, null]);
});

test("a delta that survived a loss stays behind the events fetched to fill the gap", () => {
  // Dropped: the second prompt and the first deltas of its answer. Then the loss was
  // reported, one more delta arrived, and the refetch answered.
  const survivor = delta("m2", "ld");
  const late = new WeakSet([survivor]);
  const shown = [user(1, "hi"), message(2, "m1", "Hello"), survivor];
  const caughtUp = mergeEvents(shown, [user(3, "again")], late);
  expect(caughtUp.map(({ seq }) => seq)).toEqual([1, 2, 3, null]);
  // Without the mark it would sort under the event it arrived after.
  expect(mergeEvents(shown, [user(3, "again")]).map(({ seq }) => seq)).toEqual([
    1,
    2,
    null,
    3,
  ]);
  const done = [...caughtUp, message(4, "m2", "World")];
  expect(conversation(done).map(({ kind }) => kind)).toEqual([
    "user",
    "assistant",
    "user",
    "assistant",
  ]);
  expect(texts(done)).toEqual(["Hello", "World"]);
  // A later merge keeps it before the persisted event that arrived after it.
  expect(
    mergeEvents(
      [...caughtUp, user(6, "more")],
      [message(5, "m2", "World")],
      late,
    ).map(({ seq }) => seq),
  ).toEqual([1, 2, 3, 5, 6]);
});

test("deltas that arrive before the first page stay after it", () => {
  const racing = [
    delta("m3", "par"),
    message(7, "m3", "partial"),
    delta("m4", "x"),
  ];
  const merged = mergeEvents(racing, [
    user(5, "q"),
    message(6, "m2", "earlier"),
  ]);
  expect(merged.map(({ seq }) => seq)).toEqual([5, 6, 7, null]);
  expect(texts(merged)).toEqual(["earlier", "partial", "x"]);
  // Nothing persisted is on screen yet: the page goes first, the live text after it.
  expect(
    mergeEvents([delta("m1", "a")], [user(1, "q")]).map(({ seq }) => seq),
  ).toEqual([1, null]);
});

test("an earlier page is prepended and overlapping pages are not doubled", () => {
  const shown = [user(5, "c"), message(6, "m", "C"), delta("n", "streaming")];
  const earlier = [user(3, "b"), message(4, "k", "B"), user(5, "c")];
  const merged = mergeEvents(shown, earlier);
  expect(merged.map(({ seq }) => seq)).toEqual([3, 4, 5, 6, null]);
  expect(mergeEvents(merged, earlier)).toBe(merged);
  expect(
    mergeEvents(merged, [user(3, "b"), user(3, "b"), user(1, "a")]).map(
      ({ seq }) => seq,
    ),
  ).toEqual([1, 3, 4, 5, 6, null]);
});

test("the resync cursor is the newest persisted event", () => {
  expect(lastSeq([])).toBe(0);
  expect(lastSeq([delta("m", "a")])).toBe(0);
  expect(lastSeq([user(1, "a"), message(2, "m", "b"), delta("n", "c")])).toBe(
    2,
  );
});
