import type { EnvironmentProfile } from "../../protocol/generated/EnvironmentProfile";
import type { EnvironmentTask } from "../../protocol/generated/EnvironmentTask";

export const environmentName = /^[A-Za-z_][A-Za-z0-9_]*$/;
export function relativeDirectory(path: string) {
  return (
    !path.startsWith("/") &&
    !path.includes("\\") &&
    !path.includes(":") &&
    !path.includes("\0") &&
    !path.split("/").includes("..")
  );
}

function record(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function nonempty(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function validCwd(cwd: unknown) {
  return (
    cwd === undefined || (typeof cwd === "string" && relativeDirectory(cwd))
  );
}

function validTask(task: unknown): task is EnvironmentTask {
  return (
    record(task) &&
    nonempty(task.id) &&
    nonempty(task.label) &&
    validCwd(task.cwd) &&
    Array.isArray(task.argv) &&
    nonempty(task.argv[0]) &&
    task.argv.every(
      (arg: unknown) => typeof arg === "string" && !arg.includes("\0"),
    ) &&
    (task.kind === undefined ||
      ["build", "test", "lint", "other"].includes(String(task.kind)))
  );
}

function distinct(items: { id: string }[]) {
  return new Set(items.map(({ id }) => id)).size === items.length;
}

export function validProfiles(value: unknown): value is EnvironmentProfile[] {
  return (
    Array.isArray(value) &&
    value.every(
      (profile: unknown) =>
        record(profile) &&
        nonempty(profile.id) &&
        nonempty(profile.name) &&
        validCwd(profile.cwd) &&
        (profile.shellId === undefined || nonempty(profile.shellId)) &&
        (profile.preferredAgent === undefined ||
          nonempty(profile.preferredAgent)) &&
        (profile.env === undefined ||
          (record(profile.env) &&
            Object.entries(profile.env).every(
              ([name, value]) =>
                environmentName.test(name) &&
                typeof value === "string" &&
                !value.includes("\0"),
            ))) &&
        (profile.tasks === undefined ||
          (Array.isArray(profile.tasks) &&
            profile.tasks.every(validTask) &&
            distinct(profile.tasks))),
    ) &&
    distinct(value)
  );
}

export const templates = {
  Empty: [],
  Node: [
    ["Test", ["npm", "test"], "test"],
    ["Build", ["npm", "run", "build"], "build"],
    ["Lint", ["npm", "run", "lint"], "lint"],
  ],
  Rust: [
    ["Test", ["cargo", "test"], "test"],
    ["Build", ["cargo", "build"], "build"],
    ["Lint", ["cargo", "clippy"], "lint"],
  ],
  Python: [["Test", ["pytest"], "test"]],
  "C/C++": [
    ["Build", ["cmake", "--build", "build"], "build"],
    ["Test", ["ctest", "--test-dir", "build"], "test"],
  ],
} satisfies Record<
  string,
  [string, string[], NonNullable<EnvironmentTask["kind"]>][]
>;
