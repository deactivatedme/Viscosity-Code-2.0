import type { IndexEdge } from "../../protocol/generated/IndexEdge";
import type { IndexNode } from "../../protocol/generated/IndexNode";
import type { MemoryItem } from "../../protocol/generated/MemoryItem";

export function arrangeGraph(
  nodes: readonly IndexNode[],
  edges: readonly IndexEdge[],
) {
  const ids = nodes.map(({ id }) => id).sort();
  const edgesByNode = new Map(
    ids.map((id) => [
      id,
      edges
        .filter(({ from, to }) => from === id && ids.includes(to))
        .map(({ to }) => to)
        .sort(),
    ]),
  );
  const visiting = new Set<string>();
  const visited = new Set<string>();
  const ordered: string[] = [];
  const backEdges = new Set<string>();
  const key = (a: string, b: string) => JSON.stringify([a, b]);
  function visit(id: string) {
    if (visited.has(id)) return;
    visiting.add(id);
    for (const target of edgesByNode.get(id) ?? []) {
      if (visiting.has(target)) backEdges.add(key(id, target));
      else visit(target);
    }
    visiting.delete(id);
    visited.add(id);
    ordered.unshift(id);
  }
  ids.forEach(visit);
  const layers = new Map(ids.map((id) => [id, 0]));
  for (const id of ordered) {
    for (const target of edgesByNode.get(id) ?? []) {
      if (!backEdges.has(key(id, target)))
        layers.set(
          target,
          Math.max(layers.get(target) ?? 0, (layers.get(id) ?? 0) + 1),
        );
    }
  }
  const columns = new Map<number, number>();
  return nodes
    .slice()
    .sort((a, b) => a.id.localeCompare(b.id))
    .map((node) => {
      const layer = layers.get(node.id) ?? 0;
      const row = columns.get(layer) ?? 0;
      columns.set(layer, row + 1);
      return { ...node, layer, row };
    });
}

const note = "\n[Project memory truncated at 16 KiB]\n";
const encoder = new TextEncoder();

export function renderMemory(items: readonly MemoryItem[]) {
  const cap = 16 * 1024 - encoder.encode(note).length;
  let text = "",
    size = 0;
  for (const item of items.filter(({ enabled }) => enabled)) {
    const entry = `### ${item.title}\n\n${item.body}\n\n`;
    const bytes = encoder.encode(entry);
    if (bytes.length > cap - size) {
      const prefix = bytes.subarray(0, cap - size);
      // The replacement character only indicates a partial last character here.
      let end = prefix.length;
      const decoder = new TextDecoder("utf-8", {
        fatal: true,
        ignoreBOM: true,
      });
      while (end >= 0) {
        try {
          return text + decoder.decode(prefix.subarray(0, end)) + note;
        } catch {
          end--;
        }
      }
      return text + note;
    }
    text += entry;
    size += bytes.length;
  }
  return text;
}
