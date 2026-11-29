import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { constants } from "node:os";
import { pathToFileURL } from "node:url";
import { StringDecoder } from "node:string_decoder";
import { stripVTControlCharacters } from "node:util";

function cargoFailures(lines) {
  const digest = [];
  const failed = [];
  let target = { name: "", tests: new Set() };
  const rerunTargets = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const running = line.match(
      /^\s*Running .*?\(.*[/\\]([\w-]+)-[a-f0-9]+(?:\.exe)?\)/,
    );
    const rerun = line.match(/`-p ([^ `]+)[^`]*`/);
    if (running) {
      if (target.tests.size) failed.push(target);
      target = { name: running[1].replaceAll("_", "-"), tests: new Set() };
    } else if (rerun && /^error: test failed, to rerun pass /.test(line)) {
      target.name = rerun[1];
    } else if (rerun && /^\s+`-p /.test(line)) {
      rerunTargets.push(rerun[1]);
    }
    const failedTest = line.match(/^test (.+) \.\.\. FAILED$/);
    if (failedTest) target.tests.add(failedTest[1]);
    const heading = line.match(/^---- (.+) (?:stdout|stderr) ----$/);
    if (heading) {
      target.tests.add(heading[1]);
      const block = [];
      while (
        i + 1 < lines.length &&
        !/^(?:---- |failures:|test result:)/.test(lines[i + 1])
      ) {
        const detail = lines[++i];
        if (/^\s*stack backtrace:/.test(detail)) {
          while (
            i + 1 < lines.length &&
            !/^(?:---- |failures:|test result:)/.test(lines[i + 1])
          )
            i++;
          break;
        }
        if (detail.trim()) block.push(detail);
      }
      const panic = block.findIndex((value) => /panicked at/.test(value));
      const details = panic < 0 ? [] : block.slice(panic, panic + 6);
      const output = block.slice(0, panic < 0 ? 15 : Math.min(panic, 15));
      digest.push(line, ...details, ...output);
    } else if (/^error(?:\[E\d+\])?:/.test(line)) {
      digest.push(line);
      const location = lines
        .slice(i + 1, i + 5)
        .find((item) => /^\s*--> /.test(item));
      if (location) digest.push(location);
    } else if (line === "failures:") {
      for (let j = i + 1; j < lines.length; j++) {
        if (!lines[j].trim()) continue;
        if (!/^ {4}\S/.test(lines[j])) break;
        target.tests.add(lines[j].trim());
      }
    }
  }
  if (target.tests.size) failed.push(target);
  const grouped = new Map();
  for (const [index, failure] of failed.entries()) {
    const name = rerunTargets[index] ?? (failure.name || "Rust tests");
    const tests = grouped.get(name) ?? new Set();
    for (const test of failure.tests) tests.add(test);
    grouped.set(name, tests);
  }
  const inventory = [...grouped].map(
    ([name, tests]) => `${name}: ${[...tests].join(", ")}`,
  );
  return inventory.length
    ? ["Failing tests by crate:", ...inventory, "", ...digest]
    : digest;
}

function playwrightFailures(lines) {
  const digest = [];
  const heading =
    /^\s*\d+\)\s+.*?([^\s]+\.spec\.[cm]?[jt]sx?:\d+(?::\d+)?).*?›/;
  for (let start = 0; start < lines.length; start++) {
    if (!heading.test(lines[start])) continue;
    digest.push(lines[start].trim().replace(/\s+─+$/, ""));
    let end = start + 1;
    while (
      end < lines.length &&
      !heading.test(lines[end]) &&
      !playwrightSummary.test(lines[end])
    )
      end++;
    const body = lines.slice(start + 1, end);
    const first = body.findIndex((line) => line.trim());
    if (first >= 0) {
      const error = [];
      for (const line of body.slice(first)) {
        if (
          /^\s*(?:at |\d+ \||Error Context:|attachment #|Call log:)/.test(line)
        )
          break;
        if (error.length && /^\s*(?:Error:|\w+Error:|Test timeout)/.test(line))
          break;
        error.push(line);
      }
      digest.push(...error.join("\n").trimEnd().split("\n"));
      const location = body.find((line) =>
        /\bat .*\.spec\.[cm]?[jt]sx?:\d+/.test(line),
      );
      if (location) digest.push(location.trim());
    }
    start = end - 1;
  }
  return digest;
}

const playwrightSummary =
  /^\s*\d+ (?:failed|flaky|passed|skipped|did not run)\b/;
const buildNoise =
  /^(?:dist\/assets\/|\s*(?:Compiling|Downloading|Downloaded|Finished)\s|npm (?:notice|warn update)\b|::(?:error|warning|notice)[ :])/;

export function failureDigest(output) {
  const lines = stripVTControlCharacters(output)
    .replace(/\r\n/g, "\n")
    .split("\n")
    .filter((line) => !buildNoise.test(line));
  const apt = lines.flatMap((line, index) => {
    if (!/^(?:E|Err):/.test(line)) return [];
    const detail = lines[index + 1];
    return /^\s+\S/.test(detail ?? "") ? [line, detail] : [line];
  });
  if (apt.length) return apt.join("\n");
  const summary = lines
    .filter((line) => playwrightSummary.test(line))
    .map((line) => line.trim());
  const playwright = playwrightFailures(lines);
  if (playwright.length) return [...playwright, ...summary].join("\n");

  const startup = lines.findIndex(
    (line) =>
      /(?:\bglobalSetup\b|global-setup\.[cm]?[jt]s|webServer|web server|Daemon (?:exited|startup|returned)|Vite preview|Private sshd did not listen|Building the isolated SSH test helper failed)/i.test(
        line,
      ) && /(?:error|failed|exited|timeout|timed out|at )/i.test(line),
  );
  if (startup >= 0) {
    let first = startup;
    while (first > 0 && /^\s*at /.test(lines[first])) first--;
    return [
      ...lines.slice(first, startup + 20).filter((line) => line.trim()),
      ...summary,
    ]
      .filter((line, index, list) => list.indexOf(line) === index)
      .join("\n");
  }
  const cargo = cargoFailures(lines);
  if (cargo.length) return cargo.join("\n");
  return lines
    .filter((line) => line.trim())
    .slice(-80)
    .join("\n");
}

export function escapeMessage(value) {
  return value
    .replaceAll("%", "%25")
    .replaceAll("\r", "%0D")
    .replaceAll("\n", "%0A");
}

export function annotations(label, output) {
  const title = escapeMessage(label)
    .replaceAll(",", "%2C")
    .replaceAll(":", "%3A");
  const message =
    failureDigest(output) || "The command produced no diagnostic output.";
  const chunks = [];
  const omitted = "%0A[Remaining output omitted]";
  let chunk = "";
  for (const char of message) {
    const escaped = escapeMessage(char);
    const limit = chunks.length === 7 ? 6000 - omitted.length : 6000;
    if (chunk.length + escaped.length > limit) {
      if (chunks.length === 7) {
        chunks.push(chunk + omitted);
        return chunks.map((part) => `::error title=${title} failed::${part}`);
      }
      chunks.push(chunk);
      chunk = "";
    }
    chunk += escaped;
  }
  if (chunk) chunks.push(chunk);
  return chunks.map((part) => `::error title=${title} failed::${part}`);
}

function run() {
  const [label, separator, command, ...params] = process.argv.slice(2);
  if (label === "--logs" && separator) {
    for (const path of [separator, command, ...params].filter(Boolean)) {
      if (!existsSync(path)) continue;
      const output = readFileSync(path, "utf8");
      console.log(`::group::${escapeMessage(path)}`);
      process.stdout.write(output + (output.endsWith("\n") ? "" : "\n"));
      console.log("::endgroup::");
      const tail = output.trimEnd().split("\n").slice(-40).join("\n");
      for (const annotation of annotations(path, tail)) console.log(annotation);
    }
    return;
  }
  if (!label || separator !== "--" || !command) {
    console.error(
      "Usage: node scripts/ci-run.mjs <label> -- <command> [args...]",
    );
    process.exitCode = 2;
    return;
  }

  // setup-node ships npm-cli.js next to node.exe. Bypass npm.cmd and shell parsing.
  const npmCli = join(
    dirname(process.execPath),
    "node_modules",
    "npm",
    "bin",
    "npm-cli.js",
  );
  const useNpm =
    process.platform === "win32" && command === "npm" && existsSync(npmCli);
  const child = spawn(
    useNpm ? process.execPath : command,
    useNpm ? [npmCli, ...params] : params,
    {
      stdio: ["inherit", "pipe", "pipe"],
      shell: false,
    },
  );
  let captured = "";
  for (const [input, output] of [
    [child.stdout, process.stdout],
    [child.stderr, process.stderr],
  ]) {
    const decoder = new StringDecoder("utf8");
    input.on("data", (chunk) => {
      output.write(chunk);
      captured += decoder.write(chunk);
    });
    input.on("end", () => {
      captured += decoder.end();
    });
  }
  child.on("error", (error) => {
    captured += "\n" + error.message;
  });
  child.on("close", (status, signal) => {
    if (status === 0) return;
    process.exitCode =
      status ?? (signal ? 128 + (constants.signals[signal] ?? 1) : 1);
    if (signal) captured += `\nTerminated by ${signal}`;
    const failureDir = process.env.VC_CI_FAILURE_DIR;
    if (failureDir) {
      mkdirSync(failureDir, { recursive: true });
      const record = {
        step: label,
        exitCode: process.exitCode,
        signal,
        digest: (
          failureDigest(captured) ||
          "The command produced no diagnostic output."
        ).slice(0, 12000),
      };
      writeFileSync(
        join(failureDir, `${Date.now()}-${process.pid}.json`),
        JSON.stringify(record),
      );
    }
    for (const annotation of annotations(label, captured))
      console.log(annotation);
  });
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) run();
