import type { Crew } from "../../protocol/generated/Crew";
import type { MissionOptions } from "../../protocol/generated/MissionOptions";

export type Variable = { name: string; label: string; default?: string };
export type Workflow = {
  id: string;
  name: string;
  description?: string;
  goalTemplate: string;
  variables: Variable[];
  crew: Crew;
  options: MissionOptions;
};

export const maxWorkflows = 50;
const variableName = /^[a-z_][a-z0-9_]*$/i;
const placeholder = /\\\{\{|\{\{([^{}]*)\}\}/g;

export function substitute(
  template: string,
  variables: readonly Variable[],
  values: Record<string, string | undefined>,
): string {
  return template.replace(
    placeholder,
    (match, captured: string | undefined) => {
      if (captured === undefined) return match.slice(1);
      const name = captured.trim();
      const variable = variables.find((item) => item.name === name);
      const value =
        variable &&
        (Object.hasOwn(values, name) ? values[name] : variable.default);
      if (value === undefined)
        throw new Error(
          `Enter a value for ${name || "the empty placeholder"}.`,
        );
      return value;
    },
  );
}

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

export function validateVariables(value: unknown): value is Variable[] {
  return (
    Array.isArray(value) &&
    value.every(
      (item: unknown) =>
        object(item) &&
        typeof item.name === "string" &&
        variableName.test(item.name) &&
        typeof item.label === "string" &&
        item.label.trim() !== "" &&
        (item.default === undefined || typeof item.default === "string"),
    ) &&
    new Set(value.map(({ name }) => name)).size === value.length
  );
}

export function validateTemplate(template: string, variables: Variable[]) {
  if (!template.trim()) throw new Error("Enter a goal template.");
  if (!validateVariables(variables))
    throw new Error("Give each variable a unique identifier and a label.");
  substitute(
    template,
    variables,
    Object.fromEntries(variables.map(({ name }) => [name, ""])),
  );
}

function integer(value: unknown, min: number, max: number) {
  return (
    typeof value === "number" &&
    Number.isInteger(value) &&
    value >= min &&
    value <= max
  );
}

export function validOptions(value: unknown): value is MissionOptions {
  return (
    object(value) &&
    integer(value.maxParallel, 1, 4) &&
    integer(value.maxReviewRounds, 0, 2) &&
    typeof value.approvePlan === "boolean" &&
    typeof value.approveMerges === "boolean" &&
    // Absent in workflows saved before turn limits and retries existed.
    [
      "plannerTimeoutSecs",
      "implementerTimeoutSecs",
      "reviewerTimeoutSecs",
    ].every((key) => value[key] == null || integer(value[key], 1, 86400)) &&
    (value.maxAutoRetries == null || integer(value.maxAutoRetries, 0, 3)) &&
    (value.validation === null ||
      (object(value.validation) &&
        integer(value.validation.timeoutSecs, 1, 86400) &&
        Array.isArray(value.validation.argv) &&
        typeof value.validation.argv[0] === "string" &&
        value.validation.argv[0].trim() !== "" &&
        value.validation.argv.every(
          (arg: unknown) => typeof arg === "string" && !arg.includes("\0"),
        )))
  );
}

function role(value: unknown) {
  return (
    object(value) &&
    typeof value.adapterId === "string" &&
    typeof value.permissionMode === "string" &&
    ["model", "instructions"].every(
      (key) => value[key] === null || typeof value[key] === "string",
    )
  );
}

export function validWorkflows(value: unknown): value is Workflow[] {
  return (
    Array.isArray(value) &&
    value.length <= maxWorkflows &&
    value.every(
      (item: unknown) =>
        object(item) &&
        typeof item.id === "string" &&
        item.id.trim() !== "" &&
        typeof item.name === "string" &&
        item.name.trim() !== "" &&
        typeof item.goalTemplate === "string" &&
        (item.description === undefined ||
          typeof item.description === "string") &&
        validateVariables(item.variables) &&
        validOptions(item.options) &&
        object(item.crew) &&
        role(item.crew.planner) &&
        Array.isArray(item.crew.implementers) &&
        item.crew.implementers.length >= 1 &&
        item.crew.implementers.length <= 4 &&
        item.crew.implementers.every(role) &&
        (item.crew.reviewer === null || role(item.crew.reviewer)),
    ) &&
    new Set(value.map(({ id }) => id)).size === value.length
  );
}

export function completeCrew(crew: Crew) {
  return [
    crew.planner,
    ...crew.implementers,
    ...(crew.reviewer ? [crew.reviewer] : []),
  ].every(({ adapterId, permissionMode }) => !!adapterId && !!permissionMode);
}
