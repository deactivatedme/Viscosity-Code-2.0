import {
  validOptions,
  validateVariables,
  validateTemplate,
  type Workflow,
} from "../workflows/model";
import { parseTheme } from "../../design/theme";
import type { Theme } from "../../design/theme";
import { parseVoice } from "../voice/strings";
import type { Voice } from "../voice/strings";
import type { Crew } from "../../protocol/generated/Crew";
import type { Role } from "../../protocol/generated/Role";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import { checkSharedText } from "./privateText";

export type SharedAdapter = {
  kind: "native-cli" | "acp" | "http-api";
  id: string | null;
  provider: string | null;
};
export type SharedRole = {
  adapter: SharedAdapter;
  model: string | null;
  permissionMode: string;
  instructions: string | null;
};
export type SharedCrew = {
  planner: SharedRole;
  implementers: SharedRole[];
  reviewer: SharedRole | null;
};
export type SharedWorkflow = Omit<Workflow, "id" | "name" | "crew"> & {
  crew: SharedCrew;
};
export type Bindings = Record<string, string | null>;
export type Item =
  | { kind: "theme"; name: string; data: Theme }
  | { kind: "voice"; name: string; data: Voice }
  | { kind: "crew"; name: string; data: SharedCrew }
  | { kind: "workflow"; name: string; data: SharedWorkflow }
  | { kind: "keybindings"; name: string; data: Bindings };
export type ShareItem =
  Item | { kind: "pack"; name: string; data: { items: Item[] } };

export const adapterNames: Record<string, string> = {
  "claude-code": "Claude Code (CLI)",
  codex: "Codex (CLI)",
  "devin-acp": "Devin",
  "claude-acp": "Claude Code",
  "codex-acp": "Codex",
  "cursor-acp": "Cursor",
  "antigravity-acp": "Antigravity",
  "opencode-acp": "OpenCode",
  "grok-acp": "Grok Build",
};
const nativeIds = new Set(["claude-code", "codex"]);
const acpIds = new Set([
  "cursor-acp",
  "antigravity-acp",
  "devin-acp",
  "claude-acp",
  "codex-acp",
  "opencode-acp",
  "grok-acp",
]);
const providers = new Set([
  "openai",
  "anthropic",
  "gemini",
  "openrouter",
  "ollama",
  "lmstudio",
  "openai-compatible",
]);

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw Error("Expected an object.");
  return value as Record<string, unknown>;
}
function text(value: unknown, label: string) {
  if (typeof value !== "string" || !value.trim())
    throw Error(`${label} is required.`);
  return checkSharedText(value);
}
function optionalText(value: unknown, label: string) {
  if (value === null || value === undefined || value === "") return null;
  return text(value, label);
}
function modelId(value: unknown, provider: string | null) {
  // Compatible model names can be namespaced. Their namespace is metadata,
  // while recognizable file references still fail the generic text check.
  if (
    (provider === "openrouter" || provider === "openai-compatible") &&
    typeof value === "string" &&
    /^[a-z0-9_-]+\/[a-z0-9_.:-]+$/i.test(value) &&
    !/\.(?:json|tsx?|jsx?|rs|py|md|html|css|ya?ml|txt)$/i.test(value)
  )
    return value;
  return optionalText(value, "Model");
}
function role(value: unknown): SharedRole {
  const item = record(value),
    target = record(item.adapter);
  const kind = target.kind;
  if (kind !== "native-cli" && kind !== "acp" && kind !== "http-api")
    throw Error("Unknown crew adapter kind.");
  const id = optionalText(target.id, "Adapter ID"),
    provider = optionalText(target.provider, "Provider");
  if (
    id &&
    (kind === "http-api" ||
      !(kind === "native-cli" ? nativeIds : acpIds).has(id))
  )
    throw Error("Crew adapter ID must be built in.");
  if (provider && (kind !== "http-api" || !providers.has(provider)))
    throw Error("Unknown API provider.");
  return {
    adapter: { kind, id, provider },
    model: modelId(item.model, provider),
    permissionMode: text(item.permissionMode, "Permission mode"),
    instructions: optionalText(item.instructions, "Instructions"),
  };
}
function crew(value: unknown): SharedCrew {
  const item = record(value);
  if (
    !Array.isArray(item.implementers) ||
    item.implementers.length < 1 ||
    item.implementers.length > 4
  )
    throw Error("A crew needs 1–4 implementers.");
  return {
    planner: role(item.planner),
    implementers: item.implementers.map(role),
    reviewer: item.reviewer === null ? null : role(item.reviewer),
  };
}
function checkedBindings(data: unknown): Bindings {
  return Object.fromEntries(
    Object.entries(record(data)).map(([id, chord]) => {
      if (!/^[a-z][\w.-]{0,127}$/i.test(id))
        throw Error("Invalid keybinding command ID.");
      return [id, chord === null ? null : text(chord, "Key chord")];
    }),
  );
}
function checkedItem(value: unknown): Item {
  const { kind, data, name: raw } = record(value),
    name = text(raw, "Name");
  switch (kind) {
    case "theme": {
      const theme = parseTheme(data);
      checkSharedText(theme.id);
      checkSharedText(theme.name);
      for (const palette of [theme.colors, theme.syntax, theme.terminal])
        for (const color of Object.values(palette)) {
          checkSharedText(color);
          if (/\b(?:var|env|url)\(/i.test(color))
            throw Error("Shared themes must use self-contained colors.");
        }
      return { kind, name, data: theme };
    }
    case "voice": {
      const voice = parseVoice(data);
      checkSharedText(voice.id);
      checkSharedText(voice.name);
      for (const [id, value] of Object.entries(voice.strings)) {
        if (!/^[a-z][a-z0-9_.-]*$/i.test(id))
          throw Error("Invalid shared voice string ID.");
        checkSharedText(id);
        checkSharedText(value);
      }
      return { kind, name, data: voice };
    }
    case "crew":
      return { kind, name, data: crew(data) };
    case "workflow": {
      const input = record(data);
      const goalTemplate = text(input.goalTemplate, "Goal template");
      if (!validateVariables(input.variables))
        throw new Error("Invalid workflow variables.");
      if (!validOptions(input.options))
        throw new Error("Invalid mission options.");
      const variables = input.variables.map((item) => ({
        name: item.name,
        label: text(item.label, "Variable label"),
        ...(item.default === undefined
          ? {}
          : { default: checkSharedText(item.default) }),
      }));
      validateTemplate(goalTemplate, variables);
      const options = input.options;
      const description =
        optionalText(input.description, "Description") ?? undefined;
      return {
        kind,
        name,
        data: {
          goalTemplate,
          variables,
          description,
          crew: crew(input.crew),
          options: {
            maxParallel: options.maxParallel,
            approvePlan: options.approvePlan,
            approveMerges: options.approveMerges,
            maxReviewRounds: options.maxReviewRounds,
            plannerTimeoutSecs: options.plannerTimeoutSecs,
            implementerTimeoutSecs: options.implementerTimeoutSecs,
            reviewerTimeoutSecs: options.reviewerTimeoutSecs,
            maxAutoRetries: options.maxAutoRetries,
            validation: options.validation && {
              timeoutSecs: options.validation.timeoutSecs,
              argv: options.validation.argv.map(checkSharedText),
            },
          },
        },
      };
    }
    case "keybindings":
      return { kind, name, data: checkedBindings(data) };
    case "pack":
      throw Error("A pack cannot contain another pack.");
    default:
      throw Error("Unknown shared item kind.");
  }
}
export function checkedShare(value: unknown): ShareItem {
  const item = record(value);
  if (item.kind !== "pack") return checkedItem(item);
  const { items } = record(item.data);
  if (!Array.isArray(items) || items.length < 1 || items.length > 20)
    throw Error("A pack needs 1–20 items.");
  return {
    kind: "pack",
    name: text(item.name, "Name"),
    data: { items: items.map(checkedItem) },
  };
}

export function exportCrew(
  value: Crew,
  accounts: readonly ProviderAccount[],
): SharedCrew {
  function convert(item: Role): SharedRole {
    const account = accounts.find(
      (candidate) => "api:" + candidate.id === item.adapterId,
    );
    const target: SharedAdapter = item.adapterId.startsWith("api:")
      ? { kind: "http-api", id: null, provider: account?.provider ?? null }
      : nativeIds.has(item.adapterId)
        ? { kind: "native-cli", id: item.adapterId, provider: null }
        : {
            kind: "acp",
            id: acpIds.has(item.adapterId) ? item.adapterId : null,
            provider: null,
          };
    // REST account metadata is deliberately outside the portable role shape.
    for (const privateValue of accounts.flatMap(
      ({ id, baseUrl, envVar, alias }) => [id, baseUrl, envVar, alias],
    )) {
      if (
        privateValue &&
        [item.instructions, item.model].some((field) =>
          field?.includes(privateValue),
        )
      )
        throw Error("Remove account details from the role before sharing.");
    }
    return {
      adapter: target,
      model: item.model,
      permissionMode: item.permissionMode,
      instructions: item.instructions,
    };
  }
  return {
    planner: convert(value.planner),
    implementers: value.implementers.map(convert),
    reviewer: value.reviewer ? convert(value.reviewer) : null,
  };
}

export function importCrew(
  value: SharedCrew,
  available: ReadonlySet<string>,
): Crew {
  function convert({
    adapter,
    model,
    permissionMode,
    instructions,
  }: SharedRole): Role {
    const adapterId = adapter.id && available.has(adapter.id) ? adapter.id : "";
    return {
      adapterId,
      model,
      permissionMode: adapterId ? permissionMode : "",
      instructions,
    };
  }
  return {
    planner: convert(value.planner),
    implementers: value.implementers.map(convert),
    reviewer: value.reviewer ? convert(value.reviewer) : null,
  };
}

export function bindingsReview(
  data: Bindings,
  existing: Bindings,
  known: ReadonlySet<string>,
) {
  const bindings = Object.fromEntries(
    Object.entries(data).filter(([id]) => known.has(id)),
  );
  const replaced = Object.keys(bindings).filter(
    (id) => Object.hasOwn(existing, id) && existing[id] !== bindings[id],
  );
  return {
    bindings,
    replaced,
    dropped: Object.keys(data).length - Object.keys(bindings).length,
  };
}

export function portableWorkflow(value: Workflow, crew: SharedCrew): Item {
  return {
    kind: "workflow",
    name: value.name,
    data: {
      description: value.description,
      goalTemplate: value.goalTemplate,
      variables: value.variables,
      crew,
      options: value.options,
    },
  };
}
