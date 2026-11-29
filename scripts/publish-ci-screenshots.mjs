import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  existsSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const [platform, dir, mode, localRepository] = process.argv.slice(2);
const sha = process.env.GITHUB_SHA?.slice(0, 12);
if (
  !["windows", "linux"].includes(platform) ||
  !dir ||
  !sha ||
  !/^[0-9a-f]{12}$/.test(sha) ||
  (mode !== undefined &&
    (mode !== "--dry-run" || !localRepository || !isAbsolute(localRepository)))
)
  throw new Error("Expected platform, output directory and GITHUB_SHA");
const failureDir = process.env.VC_CI_FAILURE_DIR;
const failures =
  failureDir && existsSync(failureDir)
    ? readdirSync(failureDir)
        .filter((name) => /^\d+-\d+\.json$/.test(name))
        .sort()
        .map((name) => JSON.parse(readFileSync(join(failureDir, name), "utf8")))
    : [];
const smokeOutcome = process.env.VC_SMOKE_OUTCOME ?? null;
const actionFailure = [
  ["Checkout", process.env.VC_UI_CHECKOUT_OUTCOME],
  ["Set up Node", process.env.VC_UI_NODE_OUTCOME],
  ["Restore Cargo cache", process.env.VC_UI_CACHE_OUTCOME],
].find(([, outcome]) => outcome === "failure")?.[0];
const failure = smokeOutcome === "success" ? null : failures.at(-1);
const captureInterrupted = ["failure", "cancelled"].includes(smokeOutcome);
mkdirSync(dir, { recursive: true });
writeFileSync(
  join(dir, "workflow-status.json"),
  JSON.stringify(
    {
      smokeOutcome,
      commit: process.env.GITHUB_SHA,
      failedStep:
        failure?.step ??
        actionFailure ??
        (captureInterrupted ? "Capture desktop" : null),
      digest:
        failure?.digest ??
        (actionFailure || captureInterrupted
          ? "The step ended without a saved diagnostic. See its GitHub Actions log."
          : null),
      failures,
    },
    null,
    2,
  ),
);
const entries = readdirSync(dir, { withFileTypes: true })
  .filter((entry) => entry.isFile() && /\.(png|json|log)$/i.test(entry.name))
  .map((entry) => entry.name);
if (!entries.length) throw new Error("No smoke evidence to publish");
const branch = "refs/heads/ci-screenshots";
const destination = mode === "--dry-run" ? resolve(localRepository) : "origin";
const profile = mkdtempSync(join(tmpdir(), "vc-publish-"));
const env = {
  ...process.env,
  GIT_INDEX_FILE: join(profile, "index"),
  GIT_AUTHOR_NAME: "github-actions",
  GIT_AUTHOR_EMAIL: "41898282+github-actions[bot]@users.noreply.github.com",
  GIT_COMMITTER_NAME: "github-actions",
  GIT_COMMITTER_EMAIL: "41898282+github-actions[bot]@users.noreply.github.com",
};

function git(args, required = true) {
  const result = spawnSync("git", args, { env, encoding: "utf8" });
  if (result.error) throw result.error;
  if (required && result.status !== 0) throw new Error(result.stderr.trim());
  return result;
}

try {
  if (
    mode === "--dry-run" &&
    git([
      "--git-dir",
      destination,
      "rev-parse",
      "--is-bare-repository",
    ]).stdout.trim() !== "true"
  ) {
    throw new Error("Dry run requires a local bare repository");
  }
  for (let attempt = 0; attempt < 4; attempt++) {
    const old = git(["ls-remote", "--heads", destination, branch])
      .stdout.trim()
      .split(/\s+/)[0];
    if (old) {
      git(["fetch", "--no-tags", destination, old]);
      git(["read-tree", old]);
    } else git(["read-tree", "--empty"]);
    for (const directory of [`${platform}/latest`, `${platform}/${sha}`]) {
      const previous = git(["ls-files", "-z", "--", directory])
        .stdout.split("\0")
        .filter(Boolean);
      for (const path of previous)
        git(["update-index", "--force-remove", "--", path]);
      for (const name of entries) {
        const blob = git([
          "hash-object",
          "-w",
          "--",
          join(dir, name),
        ]).stdout.trim();
        git([
          "update-index",
          "--add",
          "--cacheinfo",
          `100644,${blob},${directory}/${name}`,
        ]);
      }
    }
    const tree = git(["write-tree"]).stdout.trim();
    const commit = git([
      "-c",
      "commit.gpgsign=false",
      "commit-tree",
      tree,
      "-m",
      "CI desktop smoke screenshots",
    ]).stdout.trim();
    const push = git(
      [
        "push",
        `--force-with-lease=${branch}:${old}`,
        destination,
        `${commit}:${branch}`,
      ],
      false,
    );
    if (push.status === 0) {
      console.log(
        `${mode === "--dry-run" ? "Dry-run local publish" : "Published"} ${entries.length} files to ${platform}/${sha} and ${platform}/latest`,
      );
      break;
    }
    if (
      attempt === 3 ||
      !/stale info|\[rejected\]|cannot lock ref/i.test(push.stderr)
    )
      throw new Error(push.stderr.trim());
    await delay(1000 * (attempt + 1));
  }
} finally {
  rmSync(profile, { recursive: true, force: true });
}
