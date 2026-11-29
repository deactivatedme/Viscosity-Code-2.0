import { contributed, extensions } from "../extensions/contributions";
import { getSetting, useSetting } from "../settings/settingsStore";
import femboy from "./voices/femboy.json" with { type: "json" };

export const english = {
  "chat.greeting.morning": "Good morning",
  "chat.greeting.afternoon": "Good afternoon",
  "chat.greeting.evening": "Good evening",
  "chat.composer.placeholder": "How can I help you today?",
  "chat.nav.newChat": "New chat",
  "chat.nav.chats": "Chats",
  "welcome.tagline": "Open a folder to browse its files.",
  "welcome.openFolder": "Open Folder",
  "welcome.recent": "Recent",
  "welcome.noRecent": "No recent folders",
  "editor.empty": "No file open",
  "editor.binary": "Binary file. Not shown in the text editor.",
  "editor.banner.changed": "This file changed on disk.",
  "editor.banner.deleted": "This file was deleted on disk.",
  "editor.dialog.conflict.title": "File changed on disk",
  "editor.dialog.unsaved.title": "Save changes to {name}?",
  "editor.toast.recovered": "Restored unsaved changes in {count} file(s)",
  "explorer.dialog.delete.title": "Move “{name}”{contents} to the trash?",
  "search.placeholder": "Search",
  "search.noResults": "No results",
  "search.searching": "Searching…",
  "search.toast.replaced": "Replaced {count} occurrences in {files} files",
  "palette.placeholder": "Type a command",
  "quickOpen.placeholder": "Open a file",
  "terminal.header": "Terminal",
  "settings.title": "Settings",
  "agents.newChat": "New Chat",
  "agents.input.placeholder": "Message the agent",
  "agents.empty": "Start a chat with one of your agents",
  "agents.working": "Working…",
  "agents.permission.title": "Permission required",
  "agents.permission.allow": "Allow",
  "agents.permission.deny": "Deny",
} as const;

type StringId = keyof typeof english | `agents.${string}`;
type Params = Record<string, string | number>;
export interface Voice {
  schema: "viscosity-voice/1";
  id: string;
  name: string;
  strings: Record<string, string>;
}

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function placeholders(value: string) {
  return [...value.matchAll(/\{([\w.-]+)\}/g)].map((match) => match[1]);
}

function defaultString(id: string): string | undefined {
  return Object.hasOwn(english, id)
    ? english[id as keyof typeof english]
    : undefined;
}

export function parseVoice(value: unknown): Voice {
  if (
    !record(value) ||
    value.schema !== "viscosity-voice/1" ||
    typeof value.id !== "string" ||
    !value.id.trim() ||
    typeof value.name !== "string" ||
    !value.name.trim() ||
    !record(value.strings)
  ) {
    throw new Error("Invalid UI voice schema");
  }
  const strings: Record<string, string> = {};
  for (const [id, override] of Object.entries(value.strings)) {
    const original = defaultString(id);
    if (
      (!original && !id.startsWith("agents.")) ||
      typeof override !== "string" ||
      placeholders(override).some(
        (name) => !placeholders(original ?? "").includes(name),
      )
    ) {
      console.warn(`Ignoring invalid UI voice string: ${id}`);
      continue;
    }
    strings[id] = override;
  }
  return { schema: value.schema, id: value.id, name: value.name, strings };
}

export const builtinVoices = [parseVoice(femboy)];
export const defaultVoice: Voice = {
  schema: "viscosity-voice/1",
  id: "default",
  name: "Default",
  strings: { ...english },
};
const cached = new WeakMap<readonly unknown[], Voice[]>();
export function voiceLibrary(custom: readonly unknown[]) {
  let voices = cached.get(custom);
  if (!voices) {
    const ids = new Set(["default", ...builtinVoices.map(({ id }) => id)]);
    voices = [
      defaultVoice,
      ...builtinVoices,
      ...custom.flatMap((entry) => {
        try {
          const voice = parseVoice(entry);
          if (ids.has(voice.id)) return [];
          ids.add(voice.id);
          return [voice];
        } catch {
          return [];
        }
      }),
    ];
    cached.set(custom, voices);
  }
  return voices;
}
export const voiceChoices = voiceLibrary([]);
export function customVoices(custom: readonly unknown[]) {
  return voiceLibrary(custom).slice(builtinVoices.length + 1);
}

export function resolveText(
  voice: string,
  id: StringId,
  params: Params = {},
  custom: readonly unknown[] = [],
) {
  const override = voiceLibrary(custom).find((entry) => entry.id === voice)
    ?.strings[id];
  return (override ?? defaultString(id) ?? id).replace(
    /\{([\w.-]+)\}/g,
    (match, name: string) =>
      Object.hasOwn(params, name) ? String(params[name]) : match,
  );
}

export function text(id: StringId, params?: Params) {
  return resolveText(getSetting("appearance.voice"), id, params, [
    ...getSetting("appearance.customVoices"),
    ...contributed(extensions.getState().manifests, "voices").map(
      ({ item }) => item,
    ),
  ]);
}

export function useText(id: StringId, params?: Params) {
  return resolveText(useSetting("appearance.voice"), id, params, [
    ...useSetting("appearance.customVoices"),
    ...contributed(
      extensions((state) => state.manifests),
      "voices",
    ).map(({ item }) => item),
  ]);
}
