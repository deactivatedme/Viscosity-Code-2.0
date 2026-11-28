import { monaco } from "../editor/monacoRuntime";
import { monacoTheme } from "../editor/monacoTheme";
import { parseTheme } from "../../design/theme";
import { hex } from "./colors";
import "./previewFrame.css";

const element = document.getElementById("preview");
const themeName = "viscosity-studio-draft";
if (element) {
  const editor = monaco.editor.create(element, {
    language: "typescript",
    readOnly: true,
    automaticLayout: true,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    ariaLabel: "Read-only TypeScript theme sample",
    fontSize: 13,
    value: `// Theme Studio sample
type Project = { name: string; files: number };

const project: Project = {
  name: "Viscosity",
  files: 12,
};

function format(project: Project): string {
  return project.name + ": " + project.files;
}

console.log(format(project));`,
  });
  const apply = (event: MessageEvent) => {
    if (event.source !== window.parent || event.origin !== location.origin)
      return;
    const data = event.data as { kind?: string; theme?: unknown } | null;
    if (data?.kind !== "viscosity-theme-draft") return;
    const source = parseTheme(data.theme);
    const normalize = (values: Record<string, string>) =>
      Object.fromEntries(
        Object.entries(values).map(([key, color]) => [
          key,
          hex(color) ?? color,
        ]),
      );
    const theme = {
      ...source,
      colors: normalize(source.colors),
      syntax: normalize(source.syntax),
    };
    monaco.editor.defineTheme(themeName, monacoTheme(theme));
    monaco.editor.setTheme(themeName);
  };
  window.addEventListener("message", apply);
  window.parent.postMessage(
    "viscosity-theme-preview-ready",
    location.origin === "null" ? "*" : location.origin,
  );
  window.addEventListener(
    "pagehide",
    () => {
      window.removeEventListener("message", apply);
      editor.dispose();
    },
    { once: true },
  );
}
