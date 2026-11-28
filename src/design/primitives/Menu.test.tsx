// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { registerCommand } from "../../shell/commands";
import { MenuHost, showMenu } from "./Menu";

afterEach(cleanup);
test("navigates enabled items, type-aheads, executes, and returns focus", () => {
  const run = vi.fn();
  const stops = [
    registerCommand({ id: "a", title: "Add", category: "Test", run }),
    registerCommand({
      id: "b",
      title: "Broken",
      category: "Test",
      when: () => false,
      run,
    }),
    registerCommand({ id: "c", title: "Copy", category: "Test", run }),
  ];
  try {
    render(
      <>
        <button>Opener</button>
        <MenuHost />
      </>,
    );
    const opener = screen.getByRole("button", { name: "Opener" });
    opener.focus();
    const open = () =>
      act(() =>
        showMenu({ anchor: opener }, [
          { command: "a" },
          { command: "b" },
          { separator: true },
          { command: "c" },
        ]),
      );
    open();
    expect(document.activeElement).toBe(
      screen.getByRole("menuitem", { name: "Add" }),
    );
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(
      screen.getByRole("menuitem", { name: "Copy" }),
    );
    fireEvent.keyDown(document.activeElement!, { key: "Home" });
    fireEvent.keyDown(document.activeElement!, { key: "c" });
    expect(document.activeElement).toBe(
      screen.getByRole("menuitem", { name: "Copy" }),
    );
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });
    expect(run).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(opener);
    open();
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    expect(document.activeElement).toBe(
      screen.getByRole("menuitem", { name: "Copy" }),
    );
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(opener);
  } finally {
    stops.forEach((stop) => stop());
  }
});
