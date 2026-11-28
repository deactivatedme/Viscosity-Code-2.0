import { expect, test } from "vitest";
import type { IndexEdge } from "../../protocol/generated/IndexEdge";
import type { IndexNode } from "../../protocol/generated/IndexNode";
import type { MemoryItem } from "../../protocol/generated/MemoryItem";
import { arrangeGraph, renderMemory } from "./model";

test("layers the longest dependency chain and breaks cycles deterministically", () => {
  const nodes: IndexNode[] = ["a", "b", "c", "d"].map((id) => ({
    id,
    label: id,
    kind: "directory",
    files: 1,
    symbols: 1,
  }));
  const edges: IndexEdge[] = [
    ["a", "b"],
    ["a", "c"],
    ["b", "c"],
    ["c", "a"],
  ].map(([from, to]) => ({ from, to, weight: 1, locations: [] }));
  const arrange = (items: IndexNode[], imports: IndexEdge[]) =>
    arrangeGraph(items, imports).map(({ id, layer, row }) => [id, layer, row]);
  expect(arrange(nodes, edges)).toEqual([
    ["a", 0, 0],
    ["b", 1, 0],
    ["c", 2, 0],
    ["d", 0, 1],
  ]);
  expect(arrange(nodes.slice().reverse(), edges.slice().reverse())).toEqual(
    arrange(nodes, edges),
  );
});

test("renders enabled items and preserves UTF-8 within the prompt limit", () => {
  const row: MemoryItem = {
    id: "a",
    workspaceId: "w",
    title: "Local notes",
    body: "Example",
    category: "convention",
    source: "user",
    createdAt: "",
    updatedAt: "",
    enabled: true,
  };
  expect(renderMemory([{ ...row, enabled: false }, row])).toBe(
    "### Local notes\n\nExample\n\n",
  );
  const capped = renderMemory([{ ...row, body: "🌸".repeat(8000) }]);
  expect(new TextEncoder().encode(capped).length).toBeLessThanOrEqual(
    16 * 1024,
  );
  expect(capped).not.toContain("�");
  expect(capped).toContain("[Project memory truncated at 16 KiB]");
});
