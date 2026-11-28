// @vitest-environment jsdom
import { expect, it } from "vitest";
import { generateReplay } from "./generator";
import type { Replay } from "./generator";
import { redactLikelySecrets } from "../share/privateText";

const replay = (text: string): Replay => ({
  title: "Demo",
  agent: "Fixture",
  model: null,
  date: "2026-01-01",
  events: [
    {
      seq: 1,
      ts: "2026-01-01T00:00:00Z",
      event: { type: "assistantMessage", messageId: "one", text },
    },
  ],
});
it("embeds hostile text as JSON without creating executable DOM from it", () => {
  const text = "</script><img onerror=alert(1)> & \u2028 \u2029";
  const { html } = generateReplay(replay(text), false);
  const page = new DOMParser().parseFromString(html, "text/html");
  expect(page.querySelectorAll("script")).toHaveLength(2);
  expect(page.querySelectorAll("img")).toHaveLength(0);
  expect(
    JSON.parse(page.querySelector("#replay-data")?.textContent ?? "").events[0]
      .event.text,
  ).toBe(text);
  expect(
    page
      .querySelector('meta[http-equiv="Content-Security-Policy"]')
      ?.getAttribute("content"),
  ).toContain("default-src 'none'");
});
it("redacts the listed credential formats and counts replacements", () => {
  const credentials = [
    "sk-ant-fictional-test-key",
    "sk-or-fixture-key-123",
    "ghp_abcdefabcdefabcdef",
    "github_pat_abcdefabcdef",
    "AKIAABCDEFGHIJKLMNOP",
    "xoxb-abcde-123456789",
    "AIzaabcdefghijklmnopqrstuvwxyzZ",
    "eyJabcd.eyJdef.SIGNATURE",
    "Bearer test-credential",
    "SERVICE_KEY='sample key'",
    "MY_TOKEN=abc",
    "SECRET=def",
    'PASSWORD="abc xyz"',
  ];
  expect(redactLikelySecrets(credentials.join("\n")).count).toBe(
    credentials.length,
  );
  const { html, redactions } = generateReplay(replay(credentials.join("\n")));
  expect(redactions).toBe(credentials.length);
  for (const key of credentials) expect(html).not.toContain(key);
});
