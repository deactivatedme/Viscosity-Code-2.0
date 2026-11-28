export interface Persona {
  id: string;
  name: string;
  instructions: string;
}

const documents = import.meta.glob<string>("./builtin/*.md", {
  query: "?raw",
  import: "default",
  eager: true,
});

export const builtinPersonas: Persona[] = Object.entries(documents).map(
  ([file, document]) => {
    const id = file.slice("./builtin/".length, -".md".length);
    const name = /^#+\s+(.+)$/m.exec(document)?.[1]?.trim() ?? id;
    return { id, name, instructions: document.trim() };
  },
);
