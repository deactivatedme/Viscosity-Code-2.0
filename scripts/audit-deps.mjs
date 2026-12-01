// Dependency vulnerability check: `npm audit` and `cargo audit`. Fails on a reported
// vulnerability; cargo-audit's warnings (unmaintained or yanked crates) are printed but do not
// fail. A check that could not run is said to have not run. Locally a missing cargo-audit is
// reported and skipped; in CI (CI=true) it fails, so the check is never passed silently.
import { spawnSync } from "node:child_process";
import { dirname, join } from "node:path";

const ci = process.env.CI === "true";
let failed = false;

function run(program, args) {
  return spawnSync(program, args, {
    encoding: "utf8",
    shell: false,
    maxBuffer: 64 * 1024 * 1024,
  });
}

// npm: every dependency in package-lock.json, development tools included. npm's own script
// runs under this Node: Node refuses to start `npm.cmd` on Windows without a shell.
const npmCli =
  process.env.npm_execpath?.endsWith(".js") === true
    ? process.env.npm_execpath
    : process.platform === "win32"
      ? join(
          dirname(process.execPath),
          "node_modules",
          "npm",
          "bin",
          "npm-cli.js",
        )
      : undefined;
const npmAudit = npmCli
  ? run(process.execPath, [npmCli, "audit", "--json"])
  : run("npm", ["audit", "--json"]);
let report;
try {
  report = JSON.parse(npmAudit.stdout);
} catch {
  report = undefined;
}
const counts = report?.metadata?.vulnerabilities;
if (!counts || typeof counts.total !== "number") {
  console.error(
    `npm audit: NOT RUN (${npmAudit.error?.message ?? (npmAudit.stderr.trim() || "no report")})`,
  );
  failed = true;
} else {
  const total = counts.total;
  if (total > 0) {
    console.error(
      `npm audit: ${total} vulnerable packages (${Object.entries(counts)
        .filter(([level, count]) => level !== "total" && count)
        .map(([level, count]) => `${count} ${level}`)
        .join(", ")}). Run \`npm audit\` for details.`,
    );
    failed = true;
  } else console.log("npm audit: no known vulnerabilities");
}

// Rust: exits non-zero only for vulnerabilities unless warnings are denied, which they are not.
const version = run("cargo", ["audit", "--version"]);
if (version.status !== 0) {
  const message =
    "cargo audit: NOT RUN - cargo-audit is not installed (cargo install cargo-audit --locked)";
  console.error(message);
  if (ci) failed = true;
} else {
  const cargoAudit = spawnSync("cargo", ["audit"], {
    stdio: "inherit",
    shell: false,
  });
  if (cargoAudit.status !== 0) {
    console.error("cargo audit: vulnerabilities found, or the check failed");
    failed = true;
  } else console.log("cargo audit: no known vulnerabilities");
}

if (failed) process.exitCode = 1;
