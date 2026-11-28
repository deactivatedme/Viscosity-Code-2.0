import { expect, test, vi } from "vitest";
import { SingleFlight } from "./singleFlight";

function fixture() {
  const sent: string[] = [];
  const replies: { resolve: () => void; reject: (error: Error) => void }[] = [];
  const onError = vi.fn();
  const writer = new SingleFlight(
    (data: string) => {
      sent.push(data);
      return new Promise<void>((resolve, reject) =>
        replies.push({ resolve, reject }),
      );
    },
    (previous, next) => previous + next,
    onError,
  );
  return { writer, sent, replies, onError };
}

test("coalesces pending input in order with one write active", async () => {
  const { writer, sent, replies } = fixture();
  const first = writer.push("a");
  const second = writer.push("b");
  expect(writer.push("c")).toBe(second);
  await Promise.resolve();
  expect(sent).toEqual(["a"]);
  replies[0].resolve();
  await first;
  await Promise.resolve();
  expect(sent).toEqual(["a", "bc"]);
  replies[1].resolve();
  await writer.drained();
});

test("reports errors and still sends subsequent input", async () => {
  const { writer, sent, replies, onError } = fixture();
  const first = writer.push("a");
  const second = writer.push("b");
  await Promise.resolve();
  const failure = new Error("PTY exited");
  replies[0].reject(failure);
  await first;
  await Promise.resolve();
  expect(onError).toHaveBeenCalledWith(failure);
  expect(sent).toEqual(["a", "b"]);
  replies[1].resolve();
  await second;
});

test.each(["drop", "flush"] as const)(
  "close can %s pending input",
  async (mode) => {
    const { writer, sent, replies } = fixture();
    const first = writer.push("a");
    const pending = writer.push("b");
    const closed = writer.close(mode);
    await writer.push("c");
    expect(sent).toEqual(["a"]);
    replies[0].resolve();
    await first;
    await Promise.resolve();
    if (mode === "flush") {
      expect(sent).toEqual(["a", "b"]);
      replies[1].resolve();
    } else {
      expect(sent).toEqual(["a"]);
    }
    await pending;
    await closed;
  },
);

test("can reject the caller when a persisted update fails", async () => {
  const failure = new Error("not persisted");
  const writer = new SingleFlight<string>(
    async () => {
      throw failure;
    },
    (_previous, next) => next,
  );
  await expect(writer.push("new value")).rejects.toBe(failure);
});
