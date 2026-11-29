import { expect, type Page } from "@playwright/test";

export async function expectEditorFocus(page: Page, filename: string) {
  await expect
    .poll(() =>
      page
        .locator("[data-editor-path]:focus-within")
        .evaluateAll((editors) =>
          editors.map((editor) =>
            editor.getAttribute("data-editor-path")?.split(/[/\\]/).at(-1),
          ),
        ),
    )
    .toContain(filename);
}
