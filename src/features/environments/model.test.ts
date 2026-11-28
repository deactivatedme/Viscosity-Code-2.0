import { expect, test } from "vitest";
import { validProfiles } from "./model";

const valid = {
  id: "local",
  name: "Local",
  cwd: "project/src",
  env: { PORT: "2345" },
  tasks: [
    {
      id: "check",
      label: "Check",
      argv: ["node", "-e", 'console.log("ok")'],
      kind: "test",
    },
  ],
};

test("validates environment names, relative directories and argument vectors", () => {
  expect(validProfiles([valid])).toBe(true);
  expect(validProfiles([{ ...valid, env: { "BAD=NAME": "1" } }])).toBe(false);
  expect(validProfiles([{ ...valid, cwd: "../outside" }])).toBe(false);
  expect(validProfiles([{ ...valid, cwd: "C:\\escaped" }])).toBe(false);
  expect(
    validProfiles([{ ...valid, tasks: [{ ...valid.tasks[0], argv: [] }] }]),
  ).toBe(false);
  expect(validProfiles([valid, valid])).toBe(false);
});
