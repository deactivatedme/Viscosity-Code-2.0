import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { constants } from "node:os";
import { pathToFileURL } from "node:url";
import { StringDecoder } from "node:string_decoder";
import { stripVTControlCharacters } from "node:util";

function cargoFailures(lines) {
  const digest = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^---- .+ (?:stdout|stderr) ----$/.test(line)) {
      digest.push(line);
      const block = [];
      while (
        i + 1 < lines.length &&
        !/^(?:---- |failures:|test result:)/.test(lines[i + 1])
      ) {
        i++;
        if (lines[i].trim()) block.push(lines[i]);
      }
      const first = block.slice(0, 15);
      const panic = block.findIndex((value) => /panicked at/.test(value));
      if (panic >= 15) first.push(...block.slice(panic, panic + 2));
      digest.push(...first);
    } else if (/^error(?:\[E\d+\])?:/.test(line)) {
      digest.push(line);
      const location = lines
        .slice(i + 1, i + 5)
        .find((item) => /^\s*--> /.test(item));
      if (location) digest.push(location);
    } else if (line === "failures:") {
      const names = [];
      for (let j = i + 1; j < lines.length; j++) {
        if (!lines[j].trim()) continue;
        if (!/^ {4}\S/.test(lines[j])) break;
        names.push(lines[j]);
      }
      if (names.length) digest.push(line, ...names);
    }
  }
  return digest;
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
      !/^\s*(?:\d+ failed|\d+ passed|\d+ skipped)/.test(lines[end])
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

export function failureDigest(output) {
  const lines = stripVTControlCharacters(output)
    .replace(/\r\n/g, "\n")
    .split("\n");
  const playwright = playwrightFailures(lines);
  if (playwright.length) return playwright.join("\n");
  const cargo = cargoFailures(lines);
  if (cargo.length) return cargo.join("\n");
  return lines
    .filter((line) => line.trim())
    .slice(-60)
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
    for (const annotation of annotations(label, captured))
      console.log(annotation);
  });
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) run();
