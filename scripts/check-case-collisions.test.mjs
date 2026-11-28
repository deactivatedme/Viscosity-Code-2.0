import { test } from "node:test";
import assert from "node:assert/strict";
import { findCaseCollisions } from "./check-case-collisions.mjs";

test("finds case-folded files, directory prefixes, and TypeScript module stems", () => {
  assert.deepEqual(
    findCaseCollisions([
      "src/Breadcrumbs.tsx",
      "src/breadcrumbs.ts",
      "Src/unrelated.js",
      "images/Logo.png",
      "images/logo.png",
      "unique.ts",
      "unique.test.ts",
    ]),
    [
      ["images/Logo.png", "images/logo.png"],
      ["Src", "src"],
      ["src/Breadcrumbs.tsx", "src/breadcrumbs.ts"],
    ],
  );
  assert.deepEqual(
    findCaseCollisions(["src/Breadcrumbs.tsx", "src/breadcrumbSegments.ts"]),
    [],
  );
});
