import { expect, test } from "vitest";
import { classifyLink } from "./links";

const link = (target: string) =>
  classifyLink(target, "/work", "/work/docs/README.md");
test("classifies fragments, workspace files, HTTP URLs and blocked schemes", () => {
  expect(link("#part%20one")).toEqual({
    kind: "fragment",
    fragment: "part one",
  });
  expect(link("../a%20b.md#title")).toEqual({
    kind: "file",
    path: "/work/a b.md",
  });
  expect(link("https://example.test/path")).toEqual({
    kind: "external",
    url: "https://example.test/path",
  });
  expect(link("http://example.test")).toMatchObject({ kind: "external" });
  for (const target of [
    "javascript:alert(1)",
    "data:text/html,hi",
    "file:///etc/passwd",
    "../../other",
    "%2e%2e/%2e%2e/out",
  ]) {
    expect(link(target).kind).toBe("blocked");
  }
});
