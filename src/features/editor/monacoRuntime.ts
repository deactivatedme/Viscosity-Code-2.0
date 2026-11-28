import * as monaco from "monaco-editor";
import EditorWorker from "monaco-editor/editor/editor.worker.js?worker";
import JsonWorker from "monaco-editor/language/json/json.worker.js?worker";
import CssWorker from "monaco-editor/language/css/css.worker.js?worker";
import HtmlWorker from "monaco-editor/language/html/html.worker.js?worker";
import TypeScriptWorker from "monaco-editor/language/typescript/ts.worker.js?worker";
import {
  getSurfaceOpacity,
  getTheme,
  subscribeTheme,
} from "../../design/theme";
import { monacoTheme } from "./monacoTheme";

interface MonacoEnvironment {
  getWorker(_: string, label: string): Worker;
}

(
  globalThis as typeof globalThis & { MonacoEnvironment: MonacoEnvironment }
).MonacoEnvironment = {
  getWorker(_, label) {
    if (label === "json") return new JsonWorker();
    if (["css", "scss", "less"].includes(label)) return new CssWorker();
    if (["html", "handlebars", "razor"].includes(label))
      return new HtmlWorker();
    if (["typescript", "javascript"].includes(label))
      return new TypeScriptWorker();
    return new EditorWorker();
  },
};

function apply() {
  const theme = getTheme();
  if (!theme) return;
  monaco.editor.defineTheme(
    "viscosity",
    monacoTheme(theme, getSurfaceOpacity()),
  );
  monaco.editor.setTheme("viscosity");
}
apply();
subscribeTheme(apply);
export { monaco };
