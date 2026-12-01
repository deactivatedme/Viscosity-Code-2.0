import type { DevinSession } from "../../protocol/generated/DevinSession";
import { lifecycleLabels } from "../agents/sessionFacts";

export const unavailable = "Unavailable";

/** The same shape the host accepts: a github.com issue and nothing else. */
const issue = /^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/issues\/[1-9]\d{0,9}$/;
export function isGithubIssue(url: string) {
  return issue.test(url) && !/\/\.{1,2}\//.test(url);
}
/** The prompt offered for an issue. The user sees and can edit it before anything is sent. */
export function issuePrompt(url: string) {
  return `Resolve this GitHub issue and open a pull request with the fix: ${url}`;
}

/** The lifecycle when the vendor's status means one, otherwise the vendor's own words. */
export function statusText(
  session: Pick<DevinSession, "status" | "statusDetail" | "lifecycle">,
) {
  if (session.lifecycle) return lifecycleLabels[session.lifecycle];
  return session.statusDetail
    ? `${session.status} · ${session.statusDetail}`
    : session.status;
}
/** What the vendor reported, in its words, beside the mapped lifecycle. */
export function reportedStatus(
  session: Pick<DevinSession, "status" | "statusDetail">,
) {
  return session.statusDetail
    ? `${session.status} (${session.statusDetail})`
    : session.status;
}
export function acuText(session: Pick<DevinSession, "acusConsumed">) {
  return session.acusConsumed == null
    ? unavailable
    : session.acusConsumed.toLocaleString("en-US", {
        maximumFractionDigits: 2,
      });
}
/** ACUs the vendor reported for the given sessions; nothing reported is not zero. */
export function reportedAcus(sessions: readonly DevinSession[]) {
  const reported = sessions.flatMap(({ acusConsumed }) =>
    acusConsumed == null ? [] : [acusConsumed],
  );
  return reported.length
    ? acuText({ acusConsumed: reported.reduce((sum, n) => sum + n, 0) })
    : unavailable;
}
export function timeText(value: string | null) {
  return value ? new Date(value).toLocaleString() : unavailable;
}
/** Only an https link is offered as a link; anything else is shown as text. */
export function webLink(url: string) {
  return URL.parse(url)?.protocol === "https:";
}
export function sessionTitle(session: Pick<DevinSession, "title" | "sessionId">) {
  return session.title?.trim() || session.sessionId;
}
/** Whether the API can still end the session: the vendor reports nothing after these. */
export function ended(session: Pick<DevinSession, "status">) {
  return session.status === "exit" || session.status === "error";
}
export const sameSession = (
  a: Pick<DevinSession, "accountId" | "sessionId">,
  b: Pick<DevinSession, "accountId" | "sessionId">,
) => a.accountId === b.accountId && a.sessionId === b.sessionId;
