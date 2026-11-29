import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import {
  editorText,
  joinAsGuest,
  pair,
  startSharing,
} from "./codeshare-fixture";

test.use({ actionTimeout: 15_000 });

async function openFile(page: Page, name: string) {
  await page.getByRole("treeitem", { name, exact: true }).click();
  await expect(
    page.locator(".monaco-editor .view-lines").first(),
  ).toContainText("line one");
}

async function caretAt(page: Page, line: "first" | "last") {
  await page.locator(".monaco-editor .view-lines").first().click();
  await page.keyboard.press(line === "first" ? "Control+Home" : "Control+End");
  if (line === "first") await page.keyboard.press("End");
}

test("two people co-edit one file through the real relay", async ({
  browser,
  page,
}) => {
  test.setTimeout(180_000);
  const fixture = await pair(browser, page, "coedit", async (root) => {
    await writeFile(
      join(root, "notes.txt"),
      "line one\nline two\nline three\n",
    );
    await writeFile(join(root, ".env"), "TOKEN=hidden-from-guests\n");
  });
  const { owner, guest, root } = fixture;
  try {
    const invite = await startSharing(owner, fixture.relayUrl, { shot: true });
    await joinAsGuest(owner, guest, invite, { shot: true });
    // The guest sees the host's folder, without hidden files.
    await expect(
      guest.getByRole("treeitem", { name: "notes.txt", exact: true }),
    ).toBeVisible();
    await expect(
      guest.getByRole("treeitem", { name: ".env", exact: true }),
    ).toHaveCount(0);

    await openFile(owner, "notes.txt");
    await openFile(guest, "notes.txt");
    // Each participant sees that the other has the file open.
    await expect(
      owner.getByRole("img", { name: "Open by Grace" }),
    ).toBeVisible();

    // Both type at the same time, at different positions.
    await caretAt(owner, "first");
    await caretAt(guest, "last");
    await Promise.all([
      owner.keyboard.type(" OWNER-EDIT", { delay: 25 }),
      guest.keyboard.type("GUEST-EDIT", { delay: 25 }),
    ]);
    await expect
      .poll(async () => [await editorText(owner), await editorText(guest)])
      .toEqual([
        expect.stringContaining("OWNER-EDIT"),
        expect.stringContaining("GUEST-EDIT"),
      ]);
    await expect
      .poll(async () => (await editorText(owner)) === (await editorText(guest)))
      .toBe(true);
    const merged = await editorText(owner);
    expect(merged).toContain("line one OWNER-EDIT");
    expect(merged).toContain("GUEST-EDIT");
    // The other person's cursor is labelled with their name.
    await expect(owner.locator('[data-collab-name="Grace"]')).toBeVisible();
    await expect(guest.locator('[data-collab-name="Ada"]')).toBeVisible();
    await guest.screenshot({ path: "tmp/shots/share-coedit-guest.png" });
    await owner.screenshot({ path: "tmp/shots/share-coedit-host.png" });
    // The name flag fades two seconds after the cursor last moved.
    await expect(owner.locator('[data-collab-name="Grace"]')).toHaveAttribute(
      "data-faded",
      "true",
      { timeout: 5000 },
    );
    // Dirty is shown to everyone until someone saves.
    await expect(owner.locator("[data-dirty]").first()).toBeVisible();
    await expect(guest.locator("[data-dirty]").first()).toBeVisible();

    // A guest save writes the owner's file.
    await guest.keyboard.press("Control+S");
    await expect
      .poll(() => readFile(join(root, "notes.txt"), "utf8"))
      .toContain("GUEST-EDIT");
    expect(await readFile(join(root, "notes.txt"), "utf8")).toContain(
      "line one OWNER-EDIT",
    );
    await expect(owner.locator("[data-dirty]")).toHaveCount(0);
    await expect(guest.locator("[data-dirty]")).toHaveCount(0);

    // Undo is per user: the guest's undo removes only the guest's edit.
    await guest.locator(".monaco-editor .view-lines").first().click();
    await guest.keyboard.press("Control+End");
    await guest.waitForTimeout(600);
    await guest.keyboard.type(" UNDO-ME", { delay: 10 });
    await expect.poll(() => editorText(owner)).toContain("UNDO-ME");
    await guest.waitForTimeout(600);
    await guest.keyboard.press("Control+Z");
    await expect.poll(() => editorText(owner)).not.toContain("UNDO-ME");
    await expect.poll(() => editorText(guest)).not.toContain("UNDO-ME");
    expect(await editorText(owner)).toContain("OWNER-EDIT");
    expect(await editorText(guest)).toContain("OWNER-EDIT");

    // Revoking edit mid-session makes the guest's editor read-only, with the reason.
    await owner.getByRole("button", { name: /^Participants:/ }).click();
    const participants = owner.getByRole("dialog", { name: "Participants" });
    await expect(
      participants.locator('[data-participant="Grace"]'),
    ).toContainText("notes.txt");
    await owner.screenshot({ path: "tmp/shots/share-participants.png" });
    await participants.getByRole("switch", { name: "Edit for Grace" }).click();
    await owner.keyboard.press("Escape");
    await expect(
      guest.getByText("Read-only: Ada has not given you the edit permission."),
    ).toBeVisible();
    const before = await editorText(guest);
    await guest.locator(".monaco-editor .view-lines").first().click();
    await guest.keyboard.type("blocked");
    await guest.waitForTimeout(300);
    expect(await editorText(guest)).toBe(before);
    expect(await editorText(owner)).not.toContain("blocked");
    // The guest window never calls what guests may not use.
    await expect(
      guest.getByText(/not available to Codeshare guests/),
    ).toHaveCount(0);
  } finally {
    await fixture.cleanup();
  }
});
