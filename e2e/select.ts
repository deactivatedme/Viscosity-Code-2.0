import type { Locator } from "@playwright/test";

/** Chooses an option from the app's Select (a button that opens a listbox popover). */
export async function chooseOption(trigger: Locator, name: string) {
  await trigger.click();
  await trigger
    .page()
    .getByRole("listbox")
    .getByRole("option", { name, exact: true })
    .click();
}
