import { spawnSync } from "node:child_process";
import { relative, resolve, sep } from "node:path";
import { helperSource } from "./helper-source.mjs";

function run(program, args) {
  const child = spawnSync(program, args, { stdio: "inherit" });
  if (child.error) throw child.error;
  if (child.status !== 0) process.exit(child.status ?? 1);
}

function main() {
  const helper = helperSource(process.env, process.platform, process.arch);
  if (helper.build) {
    run("cargo", ["build", "--release", "-p", "viscosityd"]);
    helper.path = resolve("target/release/viscosityd");
  }
  const args = [];
  if (helper.path) {
    console.log(
      `Bundling the remote helper ${helper.path}${helper.digest ? ` (SHA-256 ${helper.digest})` : ""}`,
    );
    args.push(
      "--config",
      JSON.stringify({
        // Relative to src-tauri with forward slashes, as Tauri reads resource paths.
        bundle: {
          resources: {
            [relative(resolve("src-tauri"), helper.path).split(sep).join("/")]:
              "helpers/viscosityd",
          },
        },
      }),
    );
  } else
    console.warn(
      "No remote helper is bundled: set VISCOSITY_HELPER_LINUX_X64 to a Linux x86_64 viscosityd. Without it this build cannot install the helper on a server; see docs/REMOTE_SETUP.md.",
    );
  run(process.execPath, [
    resolve("node_modules/@tauri-apps/cli/tauri.js"),
    "build",
    ...args,
    ...process.argv.slice(2),
  ]);
}

// Unconditional: this file is only ever the program. What tests import is in
// helper-source.mjs, so no "am I the entry script" test can skip the build by mistake.
main();
