// @vitest-environment jsdom
import { expect, test } from "vitest";
import ink from "../../design/themes/ink.json";
import { accentForeground, applyInterfaceAppearance } from "./appearance";
import { maxThemeBytes, parseThemeImport } from "./themeLibrary";

test("interface typography scales and theme accents choose a contrasting foreground", () => {
  const root = document.createElement("div");
  applyInterfaceAppearance(root, {
    font: "Inter",
    size: 15,
    density: "compact",
    motion: "off",
  });
  expect(
    ["xs", "sm", "md", "lg", "xl"].map((key) =>
      root.style.getPropertyValue(`--vc-text-${key}`),
    ),
  ).toEqual(["13px", "14px", "15px", "17px", "22px"]);
  expect(root.dataset.density).toBe("compact");
  expect(root.dataset.motion).toBe("off");
  applyInterfaceAppearance(root, {
    font: "",
    size: 13,
    density: "comfortable",
    motion: "system",
  });
  expect(root.dataset.motion).toBeUndefined();
  expect(root.style.getPropertyValue("--vc-font-ui")).toBe("");
  expect(accentForeground("#fff")).toBe("#000000");
  expect(accentForeground("#000080")).toBe("#ffffff");
  expect(accentForeground("#f00")).toBe("#000000");
});

test("theme import validates JSON, collisions, per-theme bytes and total count", () => {
  expect(() => parseThemeImport("{bad", [])).toThrow(/valid theme JSON/);
  expect(() => parseThemeImport(JSON.stringify(ink), [])).toThrow(/built-in/);
  expect(() => parseThemeImport(" ".repeat(maxThemeBytes + 1), [])).toThrow(
    /64 KiB/,
  );
  const source = JSON.stringify({ ...ink, id: "custom", name: "Custom" });
  const first = parseThemeImport(source, []);
  expect(first.theme.id).toBe("custom");
  expect(parseThemeImport(source, [first.theme]).replacing).toBe(true);
  expect(() =>
    parseThemeImport(
      source,
      Array.from({ length: 50 }, (_, index) => ({
        ...first.theme,
        id: "another-" + index,
      })),
    ),
  ).toThrow(/50 custom themes/);
});
