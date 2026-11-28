export type Overrides = Record<string, string | null>;
export interface Binding {
  id: string;
  chord: string;
  source: "Default" | "User" | "Extension";
}

export function mergeBindings(
  defaults: ReadonlyMap<string, string>,
  overrides: Overrides,
  extension: Record<string, string> = {},
): Binding[] {
  const user = Object.entries(overrides).flatMap(([id, chord]) =>
    chord ? [{ id, chord, source: "User" as const }] : [],
  );
  const installed = Object.entries(extension).flatMap(([id, chord]) =>
    Object.hasOwn(overrides, id)
      ? []
      : [{ id, chord, source: "Extension" as const }],
  );
  const inherited = [...defaults].flatMap(([chord, id]) =>
    Object.hasOwn(overrides, id) || Object.hasOwn(extension, id)
      ? []
      : [{ id, chord, source: "Default" as const }],
  );
  return [...user, ...installed, ...inherited];
}

export function platformChord(chord: string, mac: boolean) {
  return chord
    .replace(/\bMod\b/g, mac ? "Cmd" : "Ctrl")
    .replace(/\bControl\b/g, "Ctrl");
}

export function bindingConflicts(
  bindings: Binding[],
  id: string,
  chord: string,
  mac: boolean,
) {
  const match = platformChord(chord, mac).toLowerCase();
  return [
    ...new Set(
      bindings
        .filter(
          (binding) =>
            binding.id !== id &&
            platformChord(binding.chord, mac).toLowerCase() === match,
        )
        .map((binding) => binding.id),
    ),
  ];
}
