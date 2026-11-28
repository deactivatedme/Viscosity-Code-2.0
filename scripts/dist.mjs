import { spawnSync } from "node:child_process";
import { resolve } from "node:path";

function run(program, args) {
  const child = spawnSync(program, args, { stdio: "inherit" });
  if (child.error) throw child.error;
  if (child.status !== 0) process.exit(child.status ?? 1);
}

const args = [];
if (process.platform === "linux" && process.arch === "x64") {
  run("cargo", ["build", "--release", "-p", "viscosityd"]);
  args.push(
    "--config",
    JSON.stringify({
      bundle: {
        resources: { "../target/release/viscosityd": "helpers/viscosityd" },
      },
    }),
  );
}
run(process.execPath, [
  resolve("node_modules/@tauri-apps/cli/tauri.js"),
  "build",
  ...args,
  ...process.argv.slice(2),
]);
