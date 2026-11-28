import { expect, test } from "vitest";
import { builtinPersonas } from "./personas";

test("the built-in femboy persona uses the first heading and provides instructions", () => {
  const persona = builtinPersonas.find(({ id }) => id === "femboy");
  expect(persona?.name).toBe(
    "Custom AI Instructions — Extra-Cute Femboy Persona ♡",
  );
  expect(persona?.instructions).toContain("Core Personality");
});
