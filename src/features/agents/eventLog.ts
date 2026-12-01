import type { AgentEventEnvelope } from "../../protocol/generated/AgentEventEnvelope";

/**
 * Adds fetched (persisted) events to the displayed log. Persisted events are keyed by
 * `seq`, so merging the same page again returns the same array. Unsequenced entries
 * (streamed deltas) stay where they arrived: right after the persisted event they
 * followed, or before the first one that arrived after them. Entries in `late` arrived
 * after events were lost, so what they followed is not known: they stay before the next
 * persisted event that arrived, behind everything fetched to fill the gap. Deltas of a
 * message whose final text is in the merged log are dropped.
 */
export function mergeEvents(
  current: AgentEventEnvelope[],
  page: readonly AgentEventEnvelope[],
  late?: WeakSet<AgentEventEnvelope>,
): AgentEventEnvelope[] {
  const known = new Set(current.map(({ seq }) => seq));
  const added = page.filter(({ seq }) => {
    if (seq === null || known.has(seq)) return false;
    known.add(seq);
    return true;
  });
  if (!added.length) return current;
  // [seq this entry sorts under, arrival order among entries sharing it, entry]
  const keyed: [number, number, AgentEventEnvelope][] = [];
  let next = Infinity;
  for (let index = current.length - 1; index >= 0; index--) {
    const entry = current[index];
    if (entry.seq !== null) next = entry.seq;
    keyed[index] = [
      next,
      entry.seq === null ? index - current.length : 0,
      entry,
    ];
  }
  let anchor: number | undefined;
  for (const item of keyed) {
    const [, , entry] = item;
    if (entry.seq !== null) anchor = entry.seq;
    else if (anchor !== undefined && !late?.has(entry)) {
      item[0] = anchor;
      item[1] += current.length + 1;
    }
  }
  for (const entry of added) keyed.push([entry.seq ?? 0, 0, entry]);
  const merged = keyed
    .sort((left, right) => left[0] - right[0] || left[1] - right[1])
    .map(([, , entry]) => entry);
  const final = new Set(
    merged.flatMap(({ event }) =>
      event.type === "assistantMessage" ? [event.messageId] : [],
    ),
  );
  return merged.filter(
    ({ seq, event }) =>
      seq !== null ||
      event.type !== "assistantDelta" ||
      !final.has(event.messageId),
  );
}

/** The newest persisted `seq` in the log: the cursor for asking what came after it. */
export function lastSeq(events: readonly AgentEventEnvelope[]) {
  return events.findLast(({ seq }) => seq !== null)?.seq ?? 0;
}
