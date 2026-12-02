// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { ToastList } from "../../shell/toasts";
import { ManualSetup } from "./ManualSetup";

HTMLDialogElement.prototype.showModal = function () {
  this.setAttribute("open", "");
};
HTMLDialogElement.prototype.close = function () {
  this.removeAttribute("open");
};

afterEach(cleanup);

test("Copy says the clipboard is unavailable outside a secure context", async () => {
  expect(navigator.clipboard).toBeUndefined();
  render(
    <>
      <ManualSetup close={() => undefined} />
      <ToastList />
    </>,
  );
  fireEvent.click(screen.getAllByRole("button", { name: "Copy" })[0]!);
  expect(await screen.findByText(/Clipboard is unavailable/)).toBeTruthy();
});
