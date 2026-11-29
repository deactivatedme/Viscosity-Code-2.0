import { spawnSync } from "node:child_process";
import assert from "node:assert/strict";
import { test } from "node:test";
import { annotations, escapeMessage, failureDigest } from "./ci-run.mjs";

test("extracts Cargo test names and the failing stdout block", () => {
  const captured = `running 2 tests
test tests::works ... ok
test tests::preserves_name ... FAILED

failures:

---- tests::preserves_name stdout ----

thread 'tests::preserves_name' panicked at crates/vc-fs/src/tests.rs:203:9:
assertion \`left == right\` failed
  left: "C:\\work"
 right: "C:/work"

failures:
    tests::preserves_name

test result: FAILED. 1 passed; 1 failed; 0 ignored
error: test failed, to rerun pass \`-p vc-fs --lib\``;
  const digest = failureDigest(captured);
  assert.match(
    digest,
    /---- tests::preserves_name stdout ----\nthread .*panicked at/,
  );
  assert.match(
    digest,
    /^Failing tests by crate:\nvc-fs: tests::preserves_name/,
  );
  assert.doesNotMatch(digest, /tests::works/);
});

test("includes Cargo compiler diagnostics and source locations", () => {
  const captured = `Checking vc-host v2.0.0
error[E0433]: failed to resolve: could not find \`unix\` in \`os\`
 --> crates/vc-host/src/tests.rs:3:13
  |
error: could not compile \`vc-host\` (lib test) due to 1 previous error`;
  assert.equal(
    failureDigest(captured),
    captured
      .split("\n")
      .filter((_, index) => [1, 2, 4].includes(index))
      .join("\n"),
  );
});

test("keeps Playwright title, source location and first error", () => {
  const captured = `  1) e2e/stack.spec.ts:139:1 › stores and checks the account ──────

    \x1b[31mError: expect(received).toBe(expected) failed\x1b[0m
    Expected: 3
    Received: 2
    at /workspace/e2e/stack.spec.ts:232:54

    Error Context: test-results/stack/error-context.md

  1 failed
    e2e/stack.spec.ts:139:1 › stores and checks the account`;
  const digest = failureDigest(captured);
  assert.match(digest, /stack.spec.ts:139:1 › stores and checks the account/);
  assert.match(digest, /Expected: 3\n    Received: 2/);
  assert.match(digest, /stack.spec.ts:232:54/);
  assert.doesNotMatch(digest, /\x1b|error-context/);
});

test("escapes delimiters and bounds annotation count and encoded length", () => {
  assert.equal(escapeMessage("10%\r\nfailed"), "10%25%0D%0Afailed");
  const messages = annotations("Build: W, X", "%".repeat(25000));
  assert.equal(messages.length, 8);
  assert.ok(messages.every((line) => line.split("::")[2].length <= 6000));
  assert.match(messages[0], /^::error title=Build%3A W%2C X failed::%25/);
  assert.match(messages[7], /Remaining output omitted/);
});

test("keeps the last 80 nonempty lines for other failures", () => {
  const lines = Array.from({ length: 100 }, (_, i) => `line ${i}`);
  assert.equal(failureDigest(lines.join("\n\n")), lines.slice(-80).join("\n"));
});

test("tees the command output and preserves a nonzero exit status", () => {
  const result = spawnSync(
    process.execPath,
    [
      "scripts/ci-run.mjs",
      "Fixture",
      "--",
      process.execPath,
      "-e",
      'process.stdout.write("output\\n"); process.stderr.write("failure 10%\\n"); process.exitCode = 7;',
    ],
    { encoding: "utf8" },
  );
  assert.equal(result.status, 7);
  assert.match(result.stdout, /output\n/);
  assert.match(result.stderr, /failure 10%/);
  assert.match(result.stdout, /::error title=Fixture failed::.*failure 10%25/);
});

test("puts failing tests across crate targets before details and strips backtraces", () => {
  const output = `     Running unittests src/lib.rs (target/debug/vc_pty-e0123)
test windows_tests::pty ... FAILED
---- windows_tests::pty stdout ----
thread 'windows_tests::pty' panicked at crates/vc-pty/src/lib.rs:400:9:
assertion failed
  left: None
 right: Some(7)
stack backtrace:
  0: std::panicking
  1: irrelevant frames
failures:
    windows_tests::pty
test result: FAILED. 0 passed; 1 failed
     Running tests/worktrees.rs (target/debug/worktrees-ab123.exe)
failures:
    tests::registered
test result: FAILED. 0 passed; 1 failed
error: 2 targets failed:
    \`-p vc-pty --lib\`
    \`-p vc-git --test worktrees\``;
  assert.match(
    failureDigest(output),
    /^Failing tests by crate:\nvc-pty: windows_tests::pty\nvc-git: tests::registered/,
  );
  assert.match(
    failureDigest(output),
    /lib.rs:400:9:\nassertion failed\n  left: None\n right: Some\(7\)/,
  );
  assert.doesNotMatch(
    failureDigest(output),
    /stack backtrace|irrelevant frames/,
  );
  assert.match(
    annotations("Rust tests", output)[0],
    /vc-pty: windows_tests::pty%0Avc-git: tests::registered/,
  );
});

test("retains numbered Chromium failures and summary after Vite build noise", () => {
  const vite = Array.from(
    { length: 250 },
    (_, i) => `dist/assets/chunk-${i}.js 5.00 kB`,
  ).join("\n");
  const output = `${vite}
  1) [chromium] › e2e/search.spec.ts:42:1 › opens a result ───
    Error: locator did not become visible
    at /checkout/e2e/search.spec.ts:51:5

  1 failed
  1 flaky
  56 passed`;
  const digest = failureDigest(output);
  assert.match(digest, /search.spec.ts:42:1 › opens a result/);
  assert.match(digest, /locator did not become visible/);
  assert.match(digest, /1 failed\n1 flaky\n56 passed$/);
  assert.doesNotMatch(digest, /dist\/assets/);
});

test("retains global setup startup errors and stack after build output", () => {
  const output = `dist/assets/index.js 60.0 kB
    Finished release profile
::error ::Error: Vite preview startup timed out%0A%0Aat setup
Error: Vite preview startup timed out in globalSetup
    at setup (/checkout/e2e/global-setup.ts:55:22)
    at Object.run (/playwright/runner.js:15:3)
npm notice Update available`;
  assert.equal(
    failureDigest(output),
    output.split("\n").slice(3, -1).join("\n"),
  );
});

test("prioritizes apt errors above routine package output", () => {
  const output = [
    "Err:2 http://archive.ubuntu.com/ubuntu noble InRelease",
    "  Temporary failure resolving archive.ubuntu.com",
    "E: Unable to locate package example",
    ...Array.from({ length: 100 }, (_, i) => `Unpacking package-${i}`),
  ].join("\n");
  assert.match(failureDigest(output), /^Err:2/);
  assert.match(failureDigest(output), /E: Unable to locate package example/);
  assert.match(failureDigest(output), /Temporary failure resolving/);
  assert.doesNotMatch(failureDigest(output), /Unpacking/);
});
