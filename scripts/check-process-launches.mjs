import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

let failed = false;
function inspect(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (
        !["tests", "target", "node_modules", "vc-platform"].includes(entry.name)
      )
        inspect(path);
    } else if (
      entry.name.endsWith(".rs") &&
      !/(?:^tests|_tests)\.rs$/.test(entry.name)
    ) {
      const source = readFileSync(path, "utf8");
      for (const hit of source.matchAll(/\bCommand\s*::\s*new\s*\(/g)) {
        const line = source.slice(0, hit.index).split("\n").length;
        console.error(
          `${path}:${line}: construct child commands through vc-platform`,
        );
        failed = true;
      }
    }
  }
}
inspect("crates");
inspect("src-tauri/src");
if (failed) process.exitCode = 1;
