import rules from "../../crates/vc-protocol/ordering.json" with { type: "json" };

export const MAX_IN_FLIGHT = rules.maxInFlight;

const groups = new Map(
  rules.ordered.flatMap((group) =>
    group.methods.map((method) => [method, group] as const),
  ),
);

export function orderingKey(method: string, params: object) {
  const group = groups.get(method);
  if (!group) return;
  const values = group.fields.map(
    (field) => (params as Record<string, unknown>)[field],
  );
  if (values.every((value) => typeof value === "string"))
    return JSON.stringify([group.prefix, ...values]);
}
