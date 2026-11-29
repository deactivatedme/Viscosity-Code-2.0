import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const [platform, dir] = process.argv.slice(2);
const sha = process.env.GITHUB_SHA?.slice(0, 12);
if (
  !["windows", "linux"].includes(platform) ||
  !dir ||
  !sha ||
  !/^[0-9a-f]{12}$/.test(sha)
)
  throw new Error("Expected platform, output directory and GITHUB_SHA");
mkdirSync(dir, { recursive: true });
writeFileSync(
  join(dir, "workflow-status.json"),
  JSON.stringify(
    {
      smokeOutcome: process.env.VC_SMOKE_OUTCOME ?? null,
      commit: process.env.GITHUB_SHA,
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
  for (let attempt = 0; attempt < 4; attempt++) {
    const old = git(["ls-remote", "--heads", "origin", branch])
      .stdout.trim()
      .split(/\s+/)[0];
    if (old) {
      git(["fetch", "--no-tags", "origin", old]);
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
        "origin",
        `${commit}:${branch}`,
      ],
      false,
    );
    if (push.status === 0) {
      console.log(
        `Published ${entries.length} files to ${platform}/${sha} and ${platform}/latest`,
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
