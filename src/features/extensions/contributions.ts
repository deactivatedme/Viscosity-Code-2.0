import { create } from "zustand";
import type { HostConnection } from "../../host/connection";
import type { ExtensionManifest } from "../../protocol/generated/ExtensionManifest";
import type { ExtensionContributes } from "../../protocol/generated/ExtensionContributes";
import { showError } from "../../shell/toasts";

const empty: ExtensionManifest[] = [];
export const extensions = create<{ manifests: ExtensionManifest[] }>(() => ({
  manifests: empty,
}));

export function connectExtensions(host: HostConnection) {
  let active = true;
  let sequence = 0;
  const load = () => {
    const request = ++sequence;
    void host
      .call("extensions.contributions", {})
      .then((manifests) => {
        if (active && request === sequence) extensions.setState({ manifests });
      })
      .catch((error: unknown) => {
        if (active) showError(error);
      });
  };
  const stop = host.on("extensions.changed", load);
  load();
  return () => {
    active = false;
    stop();
    extensions.setState({ manifests: empty });
  };
}

type Kind = "themes" | "voices" | "workflows" | "environmentTemplates";
export type Contribution<T> = { extension: ExtensionManifest; item: T };

export function contributed<K extends Kind>(
  manifests: ExtensionManifest[],
  kind: K,
) {
  return manifests.flatMap((extension) =>
    (extension.contributes[kind] as ExtensionContributes[K]).map((item) => ({
      extension,
      item,
    })),
  );
}

export function contributionId(value: unknown) {
  return value &&
    typeof value === "object" &&
    "id" in value &&
    typeof value.id === "string"
    ? value.id
    : undefined;
}

export function contributedBindings(
  manifests = extensions.getState().manifests,
) {
  const result: Record<string, string> = {};
  for (const extension of manifests)
    for (const [command, chord] of Object.entries(
      extension.contributes.keybindings,
    ))
      if (chord && !Object.hasOwn(result, command))
        Object.defineProperty(result, command, {
          value: chord,
          enumerable: true,
        });
  return result;
}
