import { expect, test } from "vitest";
import { substitute } from "./model";
import { encodeShare, decodeShare } from "../share/codec";
import { portableWorkflow, exportCrew } from "../share/model";
import { defaultMissionOptions } from "../missions/MissionOptionsEditor";

const variables = [
  { name: "feature", label: "Feature", default: "search" },
  { name: "target", label: "Target" },
];

test("expands explicit and default variables and handles escaped braces", () => {
  expect(
    substitute("Build {{feature}} in {{target}}; \\{{feature}}", variables, {
      target: "editor",
    }),
  ).toBe("Build search in editor; {{feature}}");
  expect(() => substitute("Build {{target}}", variables, {})).toThrow(
    "Enter a value for target.",
  );
  expect(() => substitute("{{unknown}}", variables, {})).toThrow(
    "Enter a value for unknown.",
  );
});

test("workflow share code round trips without account identifiers", async () => {
  const planner = {
    adapterId: "api:local-account-id",
    permissionMode: "chat",
    instructions: "Review the goal.",
    model: null,
  };
  const implementer = {
    adapterId: "claude-code",
    permissionMode: "acceptEdits",
    model: null,
    instructions: null,
  };
  const crew = { planner, implementers: [implementer], reviewer: null };
  const item = portableWorkflow(
    {
      id: "private-workflow-id",
      name: "Starter",
      variables,
      goalTemplate: "Build {{feature}} in {{target}}.",
      crew,
      options: defaultMissionOptions,
    },
    exportCrew(crew, []),
  );
  const decoded = await decodeShare(await encodeShare(item));
  expect(decoded).toEqual(item);
  expect(JSON.stringify(decoded)).not.toContain("private-workflow-id");
  expect(JSON.stringify(decoded)).not.toContain("local-account-id");
});
