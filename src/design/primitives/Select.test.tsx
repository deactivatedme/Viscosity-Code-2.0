// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Select } from "./settingsControls";

beforeEach(() => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
});
afterEach(cleanup);

function Harness({ change }: { change(value: string): void }) {
  const [value, setValue] = useState("comfortable");
  return (
    <Select
      label="Density"
      value={value}
      options={["compact", "comfortable", "spacious"]}
      format={(option) => option[0].toUpperCase() + option.slice(1)}
      onChange={(next) => {
        setValue(next);
        change(next);
      }}
    />
  );
}

test("opens from the keyboard, selects, closes and returns focus", () => {
  const change = vi.fn();
  render(<Harness change={change} />);
  const trigger = screen.getByRole("button", { name: "Density" });
  expect(trigger.getAttribute("aria-haspopup")).toBe("listbox");
  trigger.focus();
  act(() => {
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
  });
  const list = screen.getByRole("listbox", { name: "Density" });
  expect(document.activeElement).toBe(list);
  expect(
    screen.getByRole("option", { name: "Comfortable" }).dataset.active,
  ).toBe("true");
  fireEvent.keyDown(list, { key: "ArrowDown" });
  fireEvent.keyDown(list, { key: "ArrowDown" });
  // Wrap-around is off: the last option stays active.
  expect(screen.getByRole("option", { name: "Spacious" }).dataset.active).toBe(
    "true",
  );
  fireEvent.keyDown(list, { key: "Enter" });
  expect(change).toHaveBeenLastCalledWith("spacious");
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(document.activeElement).toBe(trigger);
  expect(trigger.textContent).toBe("Spacious");
});

test("type-ahead on the closed trigger changes the value", () => {
  const change = vi.fn();
  render(<Harness change={change} />);
  const trigger = screen.getByRole("button", { name: "Density" });
  fireEvent.keyDown(trigger, { key: "s" });
  expect(change).toHaveBeenLastCalledWith("spacious");
  expect(screen.queryByRole("listbox")).toBeNull();
});
