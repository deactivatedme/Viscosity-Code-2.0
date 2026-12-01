import type { HandoffEdits } from "../../protocol/generated/HandoffEdits";
import type { HandoffPackage } from "../../protocol/generated/HandoffPackage";
import type { RoutingResult } from "../../protocol/generated/RoutingResult";

/**
 * The agents a handoff offer lists. The host has already excluded the session's own
 * agent, agents not signed in, and agents lacking a capability the session used; agents
 * whose sign-in state is unknown come after signed-in ones. A metered
 * account is listed after an error only when the routing policy's fallback allows it; when
 * it does not, it moves to the excluded rows with that reason.
 */
export function offerRows(
  result: RoutingResult,
  manual: boolean,
  allowMetered: boolean,
): RoutingResult {
  const allowed = manual || allowMetered;
  return {
    ranked: result.ranked.filter((row) => !row.metered || allowed),
    excluded: [
      ...result.excluded,
      ...result.ranked
        .filter((row) => row.metered && !allowed)
        .map(({ adapterId, name, metered }) => ({
          adapterId,
          name,
          metered,
          reason: "metered accounts are off in the fallback settings",
        })),
    ],
  };
}

/** The host's reason for an agent whose sign-in state its CLI does not report. */
const SIGN_IN_UNKNOWN = "sign-in state unknown";

/**
 * The choice preselected in the dialog: the best agent that bills nothing extra and is
 * known to be signed in. An agent whose sign-in is unknown is listed but never preselected.
 */
export function preselected(result: RoutingResult) {
  return result.ranked.find(
    (row) => !row.metered && !row.reasons.includes(SIGN_IN_UNKNOWN),
  )?.adapterId;
}

/** The fields the user writes in the dialog, prefilled from the observed package. */
export type HandoffDraft = {
  objective: string;
  requirements: string;
  acceptanceCriteria: string;
  decisions: string;
  nextActions: string;
};

export function draft(source: HandoffPackage): HandoffDraft {
  return {
    objective: source.objective ?? "",
    requirements: source.requirements ?? "",
    acceptanceCriteria: source.acceptanceCriteria.join("\n"),
    decisions: source.decisions.join("\n"),
    nextActions: source.nextActions.join("\n"),
  };
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);

export function edits(value: HandoffDraft): HandoffEdits {
  return {
    objective: value.objective,
    requirements: value.requirements,
    acceptanceCriteria: lines(value.acceptanceCriteria),
    decisions: lines(value.decisions),
    nextActions: lines(value.nextActions),
  };
}
