import { spawnSync } from "node:child_process";

const commands = [
  [process.execPath, "scripts/check-case-collisions.mjs"],
  [process.execPath, "scripts/check-process-launches.mjs"],
  [
    process.execPath,
    "--test",
    "scripts/check-case-collisions.test.mjs",
    "scripts/ci-run.test.mjs",
    "scripts/dist.test.mjs",
  ],
  ["cargo", "fmt", "--all", "--check"],
  ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
  [
    process.execPath,
    "scripts/ci-run.mjs",
    "Rust tests",
    "--",
    "cargo",
    "test",
    "--workspace",
  ],
  [
    process.execPath,
    "scripts/ci-run.mjs",
    "typecheck",
    "--",
    "npm",
    "run",
    "typecheck",
  ],
  [process.execPath, "scripts/ci-run.mjs", "lint", "--", "npm", "run", "lint"],
  [process.execPath, "scripts/ci-run.mjs", "Vitest", "--", "npm", "test"],
  [
    process.execPath,
    "scripts/ci-run.mjs",
    "Dependency audit",
    "--",
    process.execPath,
    "scripts/audit-deps.mjs",
  ],
  [
    process.execPath,
    "scripts/ci-run.mjs",
    "build",
    "--",
    "npm",
    "run",
    "build",
  ],
];

for (const [program, ...args] of commands) {
  const result = spawnSync(program, args, { stdio: "inherit", shell: false });
  if (result.error) {
    console.error(result.error.message);
    process.exit(1);
  }
  if (result.status !== 0) process.exit(result.status ?? 1);
}
