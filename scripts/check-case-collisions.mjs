import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

export function findCaseCollisions(paths) {
  const prefixes = new Map();
  const modules = new Map();
  for (const path of paths) {
    const parts = path.split("/");
    for (let length = 1; length <= parts.length; length++) {
      const prefix = parts.slice(0, length).join("/");
      add(prefixes, prefix, prefix);
    }
    // Extensionless TypeScript imports can confuse Foo.tsx with foo.ts.
    const stem = path.replace(/\.(?:ts|tsx|mts|cts)$/i, "");
    if (stem !== path) add(modules, stem, path);
  }
  return [
    ...[...prefixes.values()].filter((group) => group.size > 1),
    ...[...modules.values()].filter(
      (group) =>
        new Set([...group].map((path) => path.replace(/\.[^.]+$/, ""))).size >
          1 && new Set([...group].map((path) => path.toLowerCase())).size > 1,
    ),
  ]
    .map((group) => [...group].sort())
    .sort((a, b) => a[0].localeCompare(b[0]));
}

function add(groups, path, entry) {
  const key = path.toLowerCase();
  if (!groups.has(key)) groups.set(key, new Set());
  groups.get(key).add(entry);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const paths = execFileSync("git", ["ls-files", "-z"], {
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  })
    .split("\0")
    .filter(Boolean);
  const collisions = findCaseCollisions(paths);
  if (collisions.length) {
    for (const group of collisions)
      console.error(
        `Case-insensitive path or TypeScript module collision: ${group.join(", ")}`,
      );
    process.exitCode = 1;
  }
}
