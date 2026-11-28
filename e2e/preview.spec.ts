import { expect } from "@playwright/test";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { workspaceTest } from "./workspace-fixture";

const markdown = [
  "# Field notes",
  "",
  "Track the equipment in the kit.",
  "",
  "| Tool | Count |",
  "| --- | --- |",
  "| Compass | 2 |",
  "",
  "- [x] Check the compass",
  "- [ ] Pack fresh batteries",
  "",
  "```ts",
  "const supplies: number = 3;",
  "```",
  "",
  "[Read the checklist](checklist.md)",
  "",
  "[Unsafe link](javascript:alert%281%29)",
  "",
  "![Remote compass](https://example.invalid/compass.png)",
  "",
].join("\n");

const test = workspaceTest(async (root) => {
  await mkdir(join(root, "docs"));
  await writeFile(join(root, "docs/README.md"), markdown);
  await writeFile(join(root, "docs/checklist.md"), "# Checklist\n");
  await writeFile(
    join(root, "picture.png"),
    Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAUAAAAC0CAIAAABqhmJGAAAFcElEQVR4nO3Yza1jRRhFUfIgAWZNBIwIAQkSYoTIiWxIgwmg1z9+bbfruqp2LWkF4NP1ben1/e7DTz8Dm/pu+i8AvpmAYWMCho19FPD3P/yYZ2/baXsFHGdvm4Dj7G0TcJy9bQKOs7dNwHH2tgk4zt42AcfZ2ybgOHvbBBxnb5uA4+xtE3CcvW0CjrO3TcBx9rYJOM7eNgHH2dsm4Dh72wQcZ2+bgOPsbRNwnL1tAo6zt03Acfa2CTjO3jYBx9nbJuA4e9sEHGdvm4Dj7G0TcNzue//+6/d7ZPY+SsBxm+69s9vPbbr3mwk4bru935yugI8YbO/KnqxXwPN/0NXsXdPz6X4e8Nv/G1cJOG6LvaPq/TzgfMMCjlt/78B6vxhwu2EBxy2+d2y9twIONyzguJX3Dq/3nYCrDQs4buW9An6egOOW3XtFve8HnGxYwHFr7r2o3q8G3GtYwHFr7hXwKAKOW3DvdfXeE3CsYQHHLbhXwAMJOG7BvQIeSMBxq+29tN47Ay41LOC41fYKeCwBx622V8BjCThutb0CHkvAcavtFfBYAo5bba+AxxJw3Gp7BTyWgONW2yvgsQQct9peAY8l4LjV9gp4LAHHrbZXwGMJOG61vQIeS8Bxq+0V8FgfBQzsRcCwMQHDxgQMG/MRK27NvRM/Yk3fPpaA45bdOyXg6auHE3DcyntfHPD0vVcQcNzKewX8PAHHLb73ZQFPX3oRAcetv/cFAU/feB0Bx22x99KAp6+7lIDjdtl7UcDTd11NwHF77R0b8PQ5LyDguO32CvghAo7bdK+A7yTguN333tltZu+jBBxnb5uA4+xtE3CcvW0CjrO3TcBx9rYJOM7eNgHH2dsm4Dh72wQcZ2+bgOPsbRNwnL1tAo6zt03Acfa2CTjO3jYBx9nbJuA4e9sEHGdvm4Dj7G0TcJy9bQKOs7dNwHH2tgk4zt42AcfZ2ybgOHvbBBxnb5uA4+xtE3CcvW0CjrO3TcBx9rYJOM7eNgHH2dsm4Dh72wQcZ2+bgOPsbRNwnL1tAt7Ab3/+8b8T9j7jtL0CXtTbaG8p7R3ltL0CXsg90T4a88p7r3DaXgFP9ky098S82t7T3vdqAp7gimhvWWHvae/7SgJ+kVdGK+Bz9gr4QrOivRXwrT+zS067ZwEPNr3YOwOuxnzaPQt4gOmVPhlwKebT7vmjgIG9CBg2JmDYmIBhYz5i/Wv616ZFPmI9Y/rjvvO+VUcHPL2uWMArxHzaPQs4boW9s953+rG9wBEBr3bQpwX8yphPuOe3sgHvctCnBfzWFe9evedbUgHvftBX2GXvqBso3fM9tg+4etCj7Lj3mXvY/Z4ftWXApx30yXsfvY0d7/kZ2wTsoO295052uedRlg7YQdt7y62bWfmer7BcwA7a3kcJePJgB23vFXun11UOeIUHnn5t9l66d3pdtYCnv+7hBz39x0zcO720XQOe/qIO2t5PTK9u9YCnv+KTD1xi7/umF7hKwNNf7qIH3p2995te46sDnv5aL37gHdn7baaXeVXA019okQfehb3Pm17pswFPf5XFH3hl9o41vdh7A57+Eps+8Grsvc70ej8NePq/fuyBV2Dvawg4/sD2nrNXwPEHtvecvQKOP7C95+wVcPyB7T1n7yUBf/jl1z572zbcK+BH2Nu2+V4Bf429baG9Av4Se9uiewX8H3vbDtgrYHu7Dtsr4Dp70wRcZ2+agOvsTRNwnb1pAq6zN03AdfamCbjO3jQB19mbJuA6e9MEXGdvmoDr7E0TcJ29aQKuszdNwHX2pgm4zt40AdfZmybgOnvTBFxnb5qA6+xNE3CdvWkCrrM3TcB19qYJuM7eNAHX2Zv2D74dccPRgUKZAAAAAElFTkSuQmCC",
      "base64",
    ),
  );
});

test("Markdown preview renders GFM, follows safe links, and updates live", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page.getByRole("treeitem", { name: "docs", exact: true }).click();
  await page.getByRole("treeitem", { name: "README.md", exact: true }).click();
  await expect(
    page.getByRole("textbox", { name: /Text editor: .*README.md$/ }),
  ).toBeFocused();
  await page.keyboard.press("Control+Alt+V");
  const preview = page.getByRole("article", { name: "Markdown preview" });
  await expect(
    preview.getByRole("heading", { name: "Field notes" }),
  ).toBeVisible();
  await expect(preview.getByRole("table")).toBeVisible();
  await expect(preview.getByRole("checkbox").first()).toBeChecked();
  await expect(preview.getByRole("checkbox").first()).toBeDisabled();
  await expect(preview.locator("pre code[data-highlighted]")).toContainText(
    "supplies",
  );
  await expect(
    preview.getByText("Remote compass (remote image not loaded)"),
  ).toBeVisible();
  await page.keyboard.press("Control+Home");
  await page.keyboard.insertText("# Live draft\n\n");
  await expect(
    preview.getByRole("heading", { name: "Live draft" }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m4a-markdown-preview.png" });
  await preview.getByRole("link", { name: "Unsafe link" }).click();
  await expect(page.getByText("Blocked link: javascript")).toBeVisible();
  await preview.getByRole("link", { name: "Read the checklist" }).click();
  await expect(page.getByRole("tab", { name: "checklist.md" })).toBeVisible();
});

test("opening a PNG shows dimensions and size in the status bar", async ({
  page,
  workspace,
}) => {
  expect(workspace).toBeTruthy();
  await page
    .getByRole("treeitem", { name: "picture.png", exact: true })
    .click();
  await expect(page.getByRole("img", { name: "picture.png" })).toBeVisible();
  await expect(page.getByRole("contentinfo")).toContainText("320 × 180");
  await expect(page.getByRole("contentinfo")).toContainText(/\d+ B|KiB/);
  await page.screenshot({ path: "tmp/shots/m4a-image.png" });
  await page.getByRole("button", { name: "Show image at 100%" }).click();
  await expect(
    page.getByRole("button", { name: "Fit image to pane" }),
  ).toBeVisible();
});

test("breadcrumbs open a sibling file", async ({ page, workspace }) => {
  expect(workspace).toBeTruthy();
  await page.getByRole("treeitem", { name: "docs", exact: true }).click();
  await page.getByRole("treeitem", { name: "README.md", exact: true }).click();
  await expect(page.locator(".monaco-editor .view-lines")).toContainText(
    "Field notes",
  );
  const crumbs = page.getByRole("navigation", { name: "Breadcrumbs" });
  await expect(crumbs.getByRole("button", { name: "README.md" })).toBeVisible();
  await page.keyboard.press("Control+Shift+Period");
  await expect(crumbs.getByRole("button", { name: "README.md" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(
    page.getByRole("option", { name: "checklist.md" }),
  ).toBeVisible();
  await page.screenshot({ path: "tmp/shots/m4a-breadcrumbs.png" });
  await page.getByRole("option", { name: "checklist.md" }).click();
  await expect(page.getByRole("tab", { name: "checklist.md" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
});
