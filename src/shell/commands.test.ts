import { expect, test } from "vitest";
import { listCommands, registerCommand } from "./commands";

test("registered commands have a non-empty palette category", () => {
  expect(() =>
    registerCommand({
      id: "test.empty",
      title: "Empty",
      category: " ",
      run() {},
    }),
  ).toThrow(/Missing command category/);
  const dispose = registerCommand({
    id: "test.categorized",
    title: "Action",
    category: "Test",
    run() {},
  });
  try {
    expect(listCommands()).toContainEqual(
      expect.objectContaining({ id: "test.categorized", category: "Test" }),
    );
    for (const command of listCommands())
      expect(command.category.trim()).not.toBe("");
  } finally {
    dispose();
  }
});
