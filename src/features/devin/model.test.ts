import { expect, test } from "vitest";
import type { DevinSession } from "../../protocol/generated/DevinSession";
import {
  acuText,
  ended,
  isGithubIssue,
  issuePrompt,
  reportedAcus,
  statusText,
  webLink,
} from "./model";

const session = (values: Partial<DevinSession>) =>
  ({ status: "running", statusDetail: null, lifecycle: null, ...values }) as DevinSession;

test("only github.com issue URLs are accepted", () => {
  expect(isGithubIssue("https://github.com/acme/widgets/issues/42")).toBe(true);
  for (const url of [
    "http://github.com/acme/widgets/issues/42",
    "https://github.com/acme/widgets/pull/42",
    "https://github.com/acme/widgets/issues/42#issuecomment-1",
    "https://github.com/acme/widgets/issues/0",
    "https://github.com/acme/../issues/42",
    "https://github.com.example.com/acme/widgets/issues/42",
    "https://example.com/?u=https://github.com/acme/widgets/issues/42",
  ])
    expect(isGithubIssue(url), url).toBe(false);
  expect(issuePrompt("https://github.com/a/b/issues/1")).toContain(
    "https://github.com/a/b/issues/1",
  );
});

test("status shows the lifecycle only when the vendor's status means one", () => {
  expect(
    statusText(session({ lifecycle: "waiting_for_approval", statusDetail: "waiting_for_approval" })),
  ).toBe("Waiting for approval");
  // Waiting for the user's input is not an approval: the vendor's words are shown.
  expect(statusText(session({ statusDetail: "waiting_for_user" }))).toBe(
    "running · waiting_for_user",
  );
  expect(statusText(session({ status: "unknown (hibernating)" }))).toBe(
    "unknown (hibernating)",
  );
  expect(ended(session({ status: "exit" }))).toBe(true);
  expect(ended(session({ status: "suspended" }))).toBe(false);
});

test("ACUs that were not reported are unavailable, never zero", () => {
  expect(acuText(session({ acusConsumed: null }))).toBe("Unavailable");
  expect(acuText(session({ acusConsumed: 0 }))).toBe("0");
  expect(reportedAcus([session({ acusConsumed: null })])).toBe("Unavailable");
  expect(
    reportedAcus([
      session({ acusConsumed: 1.25 }),
      session({ acusConsumed: null }),
      session({ acusConsumed: 2.5 }),
    ]),
  ).toBe("3.75");
});

test("only https URLs become links", () => {
  expect(webLink("https://app.devin.ai/sessions/devin-1")).toBe(true);
  expect(webLink("javascript:alert(1)")).toBe(false);
  expect(webLink("http://app.devin.ai/")).toBe(false);
  expect(webLink("not a url")).toBe(false);
});
