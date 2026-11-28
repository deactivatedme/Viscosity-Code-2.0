// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Dialog } from "./Dialog";
import { QuickPick } from "./QuickPick";

beforeEach(() => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
  HTMLDialogElement.prototype.showModal = function () {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function () {
    this.removeAttribute("open");
  };
});
afterEach(cleanup);

test("dialog traps tab focus, cancels with Escape, and restores focus", () => {
  const base = render(<button>Previous</button>);
  const previous = screen.getByRole("button", { name: "Previous" });
  previous.focus();
  const cancel = vi.fn();
  const dialog = render(
    <Dialog
      title="Confirm"
      body="Continue?"
      cancelId="cancel"
      actions={[
        { id: "yes", label: "Yes" },
        { id: "cancel", label: "Cancel" },
      ]}
      onAction={cancel}
    />,
  );
  const dismiss = screen.getByRole("button", { name: "Cancel" });
  const yes = screen.getByRole("button", { name: "Yes" });
  expect(document.activeElement).toBe(dismiss);
  fireEvent.keyDown(dismiss, { key: "Tab" });
  expect(document.activeElement).toBe(yes);
  fireEvent.keyDown(yes, { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(dismiss);
  fireEvent.keyDown(dismiss, { key: "Escape" });
  expect(cancel).toHaveBeenCalledWith("cancel");
  dialog.unmount();
  expect(document.activeElement).toBe(previous);
  base.unmount();
});

test("QuickPick filters, changes active option with the keyboard and accepts", () => {
  const select = vi.fn();
  render(
    <QuickPick
      placeholder="Find"
      items={["Open", "Save", "Split"].map((label) => ({
        id: label,
        label,
        value: label,
      }))}
      onSelect={select}
    />,
  );
  const input = screen.getByRole("combobox");
  expect(document.activeElement).toBe(input);
  fireEvent.keyDown(input, { key: "End" });
  expect(
    screen.getByRole("option", { name: "Split" }).getAttribute("aria-selected"),
  ).toBe("true");
  fireEvent.keyDown(input, { key: "ArrowUp" });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(select).toHaveBeenCalledWith("Save", "");
  fireEvent.change(input, { target: { value: "spt" } });
  expect(screen.getAllByRole("option")).toHaveLength(1);
  fireEvent.keyDown(input, { key: "Enter" });
  expect(select).toHaveBeenLastCalledWith("Split", "spt");
  fireEvent.keyDown(input, { key: "Escape" });
  expect(select).toHaveBeenLastCalledWith();
});
