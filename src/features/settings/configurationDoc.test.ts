import { describe, expect, it } from "vitest";
import doc from "../../../docs/CONFIGURATION.md?raw";
import { registry } from "./registry";

/** The settings table in docs/CONFIGURATION.md is copied from the registry; keep it exact. */
describe("docs/CONFIGURATION.md settings table", () => {
  const rows = new Map<string, string>();
  for (const line of doc.split("\n")) {
    const match = line.match(/^\| `([^`]+)` \| [^|]+ \| `(.*)` \| /);
    if (match?.[1] !== undefined && match[2] !== undefined)
      rows.set(match[1], match[2]);
  }

  it.each(Object.values(registry).map((entry) => [entry.key, entry]))(
    "documents the default of %s as valid JSON equal to the registry",
    (key, entry) => {
      const documented = rows.get(key);
      expect(documented, `${key} has no row`).toBeDefined();
      expect(JSON.parse(documented ?? "")).toEqual(entry.default);
    },
  );
});
