import type {
  LspMarkup as Markup,
  LspLocation as Location,
  LspCompletionItem as LspCompletion,
  LspCompletions,
  LspSignature,
} from "../../protocol/lspResults";
import type {
  IMarkdownString,
  IPosition,
  IDisposable,
  editor,
  languages,
} from "monaco-editor";
import type { LspRange } from "../../protocol/generated/LspRange";
import type { JsonValue } from "../../protocol/generated/serde_json/JsonValue";
import type { loadMonaco } from "../editor/documents";
import { position, range, type TextEdit } from "./positions";
import type { LanguageClient } from "./client";

type Monaco = Awaited<ReturnType<typeof loadMonaco>>;
function markdown(value: Markup | undefined): IMarkdownString | undefined {
  if (value === undefined) return undefined;
  const escape = (text: string) => text.replace(/[\\`*_[\]<>#!]/g, "\\$&");
  const text =
    typeof value === "string"
      ? value
      : value.kind === "plaintext"
        ? escape(value.value)
        : value.language
          ? "```" +
            value.language.replace(/[^\w-]/g, "") +
            "\n" +
            value.value +
            "\n```"
          : value.value;
  return { value: text, isTrusted: false, supportHtml: false };
}

function locations(monaco: Monaco, result: Location | Location[] | null) {
  return (Array.isArray(result) ? result : result ? [result] : []).map(
    (item) => ({
      uri: monaco.Uri.parse("uri" in item ? item.uri : item.targetUri),
      range: range("range" in item ? item.range : item.targetSelectionRange),
    }),
  );
}

function textEdit(item: TextEdit): languages.TextEdit {
  return { range: range(item.range), text: item.newText };
}

export function registerProviders(
  monaco: Monaco,
  client: LanguageClient,
  language: string,
): IDisposable[] {
  const { languages } = monaco;
  const call = <T>(
    method: Parameters<LanguageClient["request"]>[0],
    model: editor.ITextModel,
    cursor?: IPosition,
    args?: JsonValue,
  ) => client.request<T>(method, model, cursor && position(cursor), args);
  const resolved = new WeakMap<
    languages.CompletionItem,
    { model: editor.ITextModel; item: LspCompletion }
  >();
  const kinds = [
    "Text",
    "Method",
    "Function",
    "Constructor",
    "Field",
    "Variable",
    "Class",
    "Interface",
    "Module",
    "Property",
    "Unit",
    "Value",
    "Enum",
    "Keyword",
    "Snippet",
    "Color",
    "File",
    "Reference",
    "Folder",
    "EnumMember",
    "Constant",
    "Struct",
    "Event",
    "Operator",
    "TypeParameter",
  ] as const;
  return [
    languages.registerCompletionItemProvider(language, {
      triggerCharacters: [".", ":", ">", "/", '"', "'", "@"],
      async provideCompletionItems(model, cursor, context) {
        const result = await call<LspCompletions>("completion", model, cursor, {
          context: {
            triggerKind: context.triggerKind + 1,
            triggerCharacter: context.triggerCharacter ?? null,
          },
        });
        const word = model.getWordUntilPosition(cursor);
        const fallback = {
          startLineNumber: cursor.lineNumber,
          endLineNumber: cursor.lineNumber,
          startColumn: word.startColumn,
          endColumn: word.endColumn,
        };
        const items = Array.isArray(result) ? result : (result?.items ?? []);
        const suggestions = items.map((item): languages.CompletionItem => {
          const edit = item.textEdit;
          const suggestion = {
            label: item.label,
            kind: languages.CompletionItemKind[
              kinds[(item.kind ?? 1) - 1] ?? "Text"
            ],
            documentation: markdown(item.documentation),
            detail: item.detail,
            sortText: item.sortText,
            filterText: item.filterText,
            insertText: edit?.newText ?? item.insertText ?? item.label,
            insertTextRules:
              item.insertTextFormat === 2
                ? languages.CompletionItemInsertTextRule.InsertAsSnippet
                : undefined,
            commitCharacters: item.commitCharacters,
            additionalTextEdits: item.additionalTextEdits?.map(textEdit),
            range: !edit
              ? fallback
              : "range" in edit
                ? range(edit.range)
                : {
                    insert: range(edit.insert),
                    replace: range(edit.replace),
                  },
          };
          resolved.set(suggestion, { model, item });
          return suggestion;
        });
        return {
          suggestions,
          incomplete: !Array.isArray(result) && result?.isIncomplete,
        };
      },
      async resolveCompletionItem(item) {
        const original = resolved.get(item);
        if (!original) return item;
        const value = await call<LspCompletion>(
          "resolveCompletion",
          original.model,
          undefined,
          original.item as unknown as JsonValue,
        );
        return value
          ? {
              ...item,
              detail: value.detail ?? item.detail,
              documentation:
                markdown(value.documentation) ?? item.documentation,
              additionalTextEdits:
                value.additionalTextEdits?.map(textEdit) ??
                item.additionalTextEdits,
            }
          : item;
      },
    }),
    languages.registerHoverProvider(language, {
      async provideHover(model, cursor) {
        const result = await call<{
          contents: Markup | Markup[];
          range?: LspRange;
        }>("hover", model, cursor);
        if (!result) return null;
        return {
          range: result.range && range(result.range),
          contents: [result.contents]
            .flat()
            .flatMap((value) => markdown(value) ?? []),
        };
      },
    }),
    languages.registerSignatureHelpProvider(language, {
      signatureHelpTriggerCharacters: ["(", ","],
      signatureHelpRetriggerCharacters: [","],
      async provideSignatureHelp(model, cursor) {
        const result = await call<LspSignature>("signatureHelp", model, cursor);
        if (!result) return null;
        return {
          dispose() {},
          value: {
            activeSignature: result.activeSignature ?? 0,
            activeParameter: result.activeParameter ?? 0,
            signatures: result.signatures.map((item) => ({
              ...item,
              documentation: markdown(item.documentation),
              parameters: (item.parameters ?? []).map((parameter) => ({
                ...parameter,
                documentation: markdown(parameter.documentation),
              })),
            })),
          },
        };
      },
    }),
    languages.registerDefinitionProvider(language, {
      async provideDefinition(model, cursor) {
        const definitions = locations(
          monaco,
          await call<Location | Location[]>("definition", model, cursor),
        );
        // Some servers return both the import alias and its declaration.
        const acrossFiles = definitions.filter(
          (item) => item.uri.toString() !== model.uri.toString(),
        );
        return acrossFiles.length ? acrossFiles : definitions;
      },
    }),
    languages.registerReferenceProvider(language, {
      async provideReferences(model, cursor, context) {
        return locations(
          monaco,
          await call<Location[]>("references", model, cursor, {
            context: { includeDeclaration: context.includeDeclaration },
          }),
        );
      },
    }),
    languages.registerDocumentFormattingEditProvider(language, {
      displayName: "Language server",
      async provideDocumentFormattingEdits(model, options) {
        return (
          (await call<TextEdit[]>("format", model, undefined, {
            options: {
              tabSize: options.tabSize,
              insertSpaces: options.insertSpaces,
            },
          })) ?? []
        ).map(textEdit);
      },
    }),
    languages.registerDocumentSymbolProvider(language, {
      async provideDocumentSymbols(model) {
        const items = await client.symbols(model);
        const list = (symbols: typeof items): languages.DocumentSymbol[] =>
          symbols.map((item) => ({
            name: item.name,
            kind: Math.max(0, item.kind - 1),
            detail: "",
            range: range(item.range),
            selectionRange: range(item.selectionRange),
            tags: [],
            children: list(item.children ?? []),
          }));
        return list(items);
      },
    }),
  ];
}
