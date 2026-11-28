// @vitest-environment jsdom
import { expect, test } from "vitest";
import ink from "./themes/ink.json";
import paper from "./themes/paper.json";
import { applyTheme, parseTheme } from "./theme";

test("validates and applies built-in palettes", () => {
  expect(parseTheme(ink)).toEqual(ink);
  applyTheme(parseTheme(paper));
  expect(document.documentElement.dataset.themeType).toBe("light");
  expect(document.documentElement.style.getPropertyValue("--vc-bg-0")).toBe(
    paper.colors["bg-0"],
  );
  expect(document.documentElement.style.getPropertyValue("--vc-term-red")).toBe(
    paper.terminal.red,
  );
});

test("reports the invalid theme field", () => {
  expect(() => parseTheme(null)).toThrow(/schema/);
  expect(() => parseTheme({ ...ink, type: "other" })).toThrow(/type/);
  expect(() => parseTheme({ ...ink, colors: {} })).toThrow(/colors.bg-0/);
  expect(() =>
    parseTheme({ ...ink, syntax: { ...ink.syntax, comment: "bogus" } }),
  ).toThrow(/syntax.comment/);
});

test("themes can override individual radii and switching restores the token cascade", () => {
  const root = document.documentElement;
  const theme = parseTheme({
    ...ink,
    shape: { "radius-1": "6px", "radius-2": "10px" },
  });
  applyTheme(theme);
  expect(root.style.getPropertyValue("--vc-radius-1")).toBe("6px");
  expect(root.style.getPropertyValue("--vc-radius-2")).toBe("10px");
  applyTheme(parseTheme(ink));
  expect(root.style.getPropertyValue("--vc-radius-1")).toBe("");
  expect(root.style.getPropertyValue("--vc-radius-2")).toBe("");
  for (const invalid of ["0", "-1px", "17px", "1rem", "calc(1px)", 5]) {
    expect(() =>
      parseTheme({ ...ink, shape: { "radius-1": invalid } }),
    ).toThrow(/shape.radius-1/);
  }
  expect(parseTheme({ ...ink, shape: { "radius-2": "16px" } }).shape).toEqual({
    "radius-2": "16px",
  });
  expect(() => parseTheme({ ...ink, shape: { "radius-3": "8px" } })).toThrow(
    /Unknown theme key/,
  );
});

test("parses typography and clears overrides for the UI stacks", () => {
  const theme = parseTheme({
    ...ink,
    typography: { display: "serif", prose: "serif" },
  });
  expect(theme.typography).toEqual({ display: "serif", prose: "serif" });
  expect(() =>
    parseTheme({ ...ink, typography: { display: "custom" } }),
  ).toThrow("typography.display");
  expect(() => parseTheme({ ...ink, typography: { code: "serif" } })).toThrow(
    "typography.code",
  );
  applyTheme(theme);
  expect(
    document.documentElement.style.getPropertyValue("--vc-font-prose"),
  ).toContain("Source Serif");
  applyTheme(parseTheme(ink));
  expect(
    document.documentElement.style.getPropertyValue("--vc-font-prose"),
  ).toBe("");
});
