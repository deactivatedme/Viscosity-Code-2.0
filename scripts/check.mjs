import { spawnSync } from "node:child_process";

const commands = [
  ["cargo", "fmt", "--all", "--check"],
  ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
  ["cargo", "test", "--workspace"],
  ["npm", "run", "typecheck"],
  ["npm", "run", "lint"],
  ["npm", "test"],
  ["npm", "run", "build"],
];

for (const [program, ...args] of commands) {
  const result = spawnSync(program, args, { stdio: "inherit", shell: false });
  if (result.error) {
    console.error(result.error.message);
    process.exit(1);
  }
  if (result.status !== 0) process.exit(result.status ?? 1);
}
