import { getSetting, setSetting } from "../settings/settingsStore";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import { maxWorkflows, validWorkflows, type Workflow } from "./model";

export function readWorkflows(value: unknown) {
  return validWorkflows(value) ? value : [];
}

export async function saveWorkflow(value: Workflow) {
  const items = readWorkflows(getSetting("workflows.items"));
  const exists = items.some(({ id }) => id === value.id);
  if (!exists && items.length >= maxWorkflows)
    throw new Error("Save up to 50 workflows.");
  const next = exists
    ? items.map((item) => (item.id === value.id ? value : item))
    : [...items, value];
  await setSetting("workflows.items", next as unknown as JsonValue[]);
}

export async function deleteWorkflow(id: string) {
  const next = readWorkflows(getSetting("workflows.items")).filter(
    (item) => item.id !== id,
  );
  await setSetting("workflows.items", next as unknown as JsonValue[]);
}
