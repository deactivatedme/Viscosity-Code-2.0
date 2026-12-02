import { useEffect } from "react";
import type { Mission } from "../../protocol/generated/Mission";
import type { MissionTask } from "../../protocol/generated/MissionTask";
import { githubStore } from "../github/GithubSession";
import { MissionButton } from "./commandButton";
import { pullRequestBody } from "./model";

/** Push the mission's integration branch and open a pull request for it. Each asks first;
 * nothing is pushed or merged automatically. Hidden without a repository session (guests). */
export function MissionPublish({
  mission,
  tasks,
}: {
  mission: Mission;
  tasks: readonly MissionTask[];
}) {
  const github = githubStore((state) => state.session);
  const signedIn = githubStore((state) => !!state.status?.authenticated);
  const known = githubStore(
    (state) => state.status !== undefined || state.statusError !== undefined,
  );
  // Source Control may not be mounted (collapsed sidebar), so ask gh here too.
  useEffect(() => {
    if (github && !known) void github.refresh();
  }, [github, known]);
  if (!github) return null;
  const branch = mission.integrationBranch;
  return (
    <>
      <MissionButton
        command={`${mission.id}.publish.push`}
        label="Push Branch…"
        title={`Push ${branch} to the remote`}
        action={() => github.push(branch)}
      />
      <MissionButton
        command={`${mission.id}.publish.pullRequest`}
        label="Open Pull Request…"
        disabled={!signedIn}
        title={
          signedIn
            ? `Create a pull request from ${branch}`
            : known
              ? "The GitHub CLI is not signed in (see Source Control)"
              : "GitHub CLI state: Unavailable"
        }
        action={() =>
          github.openCreate({
            head: branch,
            base: mission.baseRef,
            title: mission.title,
            body: pullRequestBody(mission, tasks),
          })
        }
      />
    </>
  );
}
