import type { EnvironmentProfile } from "../../protocol/generated/EnvironmentProfile";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import {
  getSetting,
  useSetting,
  type Scope,
  setSetting,
} from "../settings/settingsStore";
import { validProfiles } from "./model";

export function readProfiles(value: unknown) {
  return validProfiles(value) ? value : [];
}

export function activeEnvironment() {
  const id = getSetting("environments.active");
  return readProfiles(getSetting("environments.profiles")).find(
    (profile) => profile.id === id,
  );
}

export function useEnvironment() {
  const id = useSetting("environments.active");
  return readProfiles(useSetting("environments.profiles")).find(
    (profile) => profile.id === id,
  );
}

export function saveProfiles(profiles: EnvironmentProfile[], scope: Scope) {
  return setSetting(
    "environments.profiles",
    profiles as unknown as JsonValue[],
    scope,
  );
}

export function profileDirectory(
  root: string,
  separator: "/" | "\\",
  cwd?: string,
) {
  return cwd
    ? root +
        (root.endsWith(separator) ? "" : separator) +
        cwd.replaceAll("/", separator)
    : root;
}
