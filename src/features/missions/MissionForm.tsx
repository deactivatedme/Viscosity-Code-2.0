import { visibleAdapters } from "../agents/catalog";
import { defaultAdapter } from "../agents/defaultAdapter";
import { useSetting } from "../settings/settingsStore";
import { ShareButton } from "../share/ShareButton";
import { exportCrew } from "../share/model";
import { stackStore } from "../stack/StackUI";
import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { confirm, ModalFrame } from "../../design/primitives/Dialog";
import { Select, Switch } from "../../design/primitives/settingsControls";
import { HostError } from "../../host/connection";
import type { Crew } from "../../protocol/generated/Crew";
import type { CrewRecord } from "../../protocol/generated/CrewRecord";
import type { GitBranches } from "../../protocol/generated/GitBranches";
import type { Role } from "../../protocol/generated/Role";
import { agentStore } from "../agents/AgentUI";
import { ACCEPT, CANCEL } from "./MissionUI";
import type { MissionUI } from "./MissionUI";
import { MissionButton, useMissionCommand } from "./commandButton";
import { RoleEditor, missionRole } from "./RoleEditor";
import { useMissionOptions } from "./MissionOptionsEditor";
import { SaveWorkflowDialog } from "../workflows/SaveWorkflowDialog";
import { createMission } from "./createMission";
import type { MissionPlanStep } from "../../protocol/generated/MissionPlanStep";
import { PlanEditor } from "./PlanEditor";
import { cleanStep, emptySpec } from "./model";
import styles from "./missions.module.css";

export function MissionForm({ ui }: { ui: MissionUI }) {
  const showCli = useSetting("agents.showCliIntegrations");
  const adapters = visibleAdapters(
    agentStore((state) => state.adapters),
    showCli,
  );
  const [goal, setGoal] = useState("");
  const [branch, setBranch] = useState("");
  const [branches, setBranches] = useState<GitBranches>();
  const [crews, setCrews] = useState<CrewRecord[]>([]);
  const [crewId, setCrewId] = useState("");
  const [requireAgentChoice, setRequireAgentChoice] = useState(false);
  const [draft, setDraft] = useState<Crew>();
  // Tasks written by the user (no planner runs); undefined while a planner plans.
  const [tasks, setTasks] = useState<MissionPlanStep[]>();
  const missionOptions = useMissionOptions();
  const [shareWorkflow, setShareWorkflow] = useState(false);
  const [preflight, setPreflight] = useState<string[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [saveName, setSaveName] = useState<string>();
  const preferred = useSetting("agents.defaultAdapter");
  const first = defaultAdapter(adapters, preferred, showCli);
  const editorAdapter = defaultAdapter(
    adapters.filter(({ descriptor }) => descriptor.kind !== "http-api"),
    preferred,
    showCli,
  );
  const chosen = draft ?? {
    planner: missionRole(first, false),
    implementers: [missionRole(editorAdapter, true)],
    reviewer: null,
  };
  function resolveRole(value: Role, editing: boolean) {
    const fallback = editing ? editorAdapter : first;
    if (value.adapterId || !fallback || requireAgentChoice) return value;
    return {
      ...missionRole(fallback, editing),
      instructions: value.instructions,
    };
  }
  const crew: Crew = {
    planner: resolveRole(chosen.planner, false),
    implementers: chosen.implementers.map((value) => resolveRole(value, true)),
    reviewer: chosen.reviewer ? resolveRole(chosen.reviewer, false) : null,
  };
  const root = ui.editor.workspace.rootPath;
  const workspaceId = ui.editor.workspace.id;

  useEffect(() => {
    let active = true;
    void ui.host
      .call("git.info", { root })
      .then(async (info) => {
        if (!active) return;
        const problems = [];
        if (!info.isRepo) problems.push("This folder is not a Git repository.");
        else {
          if (!info.hasCommits)
            problems.push("The Git repository has no commits.");
          if (!info.identityConfigured)
            problems.push("Git user.name and user.email are not configured.");
          const refs = await ui.host.call("git.branches", { root });
          if (active) {
            setBranches(refs);
            setBranch(refs.current ?? "");
          }
        }
        if (active) setPreflight(problems);
      })
      .catch((error: unknown) => {
        if (active) setPreflight([HostError.from(error).message]);
      });
    void ui.host
      .call("crews.list", {})
      .then(({ crews }) => {
        if (active) setCrews(crews);
      })
      .catch((error: unknown) => {
        if (active) setError(HostError.from(error).message);
      });
    return () => {
      active = false;
    };
  }, [ui, root]);

  function update(next: Crew) {
    setDraft(next);
    setCrewId("");
    setError("");
  }
  const disabled =
    busy ||
    !goal.trim() ||
    !branch ||
    missionOptions.invalid ||
    preflight.length > 0 ||
    (!tasks && !crew.planner.adapterId) ||
    (!!tasks &&
      (!tasks.length ||
        tasks.some(
          (task) => !task.key || !task.title.trim() || !task.description.trim(),
        ))) ||
    crew.implementers.some((role) => !role.adapterId) ||
    (!!crew.reviewer && !crew.reviewer.adapterId);
  async function start() {
    setBusy(true);
    setError("");
    try {
      const params = {
        workspaceId,
        goal,
        baseRef: branch,
        crew,
        options: missionOptions.options,
        tasks: tasks?.map(cleanStep),
      };
      const mission = await createMission(ui.host, params);
      if (!mission) return;
      ui.open(mission.id);
      ui.editor.closeNewMission();
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  const submit = useMissionCommand(
    "missions.form.start",
    "Start Mission",
    start,
    disabled,
  );
  async function save() {
    if (!saveName?.trim()) return;
    try {
      const saved = await ui.host.call("crews.save", {
        name: saveName,
        crew,
        id: crewId || undefined,
      });
      setCrews((previous) => [
        ...previous.filter((item) => item.id !== saved.id),
        saved,
      ]);
      setCrewId(saved.id);
      setDraft(saved.crew);
      setSaveName(undefined);
      setError("");
    } catch (error) {
      setError(HostError.from(error).message);
    }
  }
  const saveCrew = useMissionCommand(
    "missions.crews.save",
    "Save Crew",
    save,
    !saveName?.trim(),
  );
  async function deleteCrew() {
    if (
      (await confirm({
        title: "Delete saved crew?",
        body: "Existing missions will retain their crew.",
        actions: [{ ...ACCEPT, label: "Delete Crew" }, CANCEL],
        cancelId: CANCEL.id,
      })) !== ACCEPT.id
    )
      return;
    await ui.host.call("crews.delete", { id: crewId });
    setCrews((old) => old.filter(({ id }) => id !== crewId));
    setCrewId("");
  }

  return (
    <div className={styles.content}>
      <div className={styles.form}>
        <h1>New Mission</h1>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <label>
            Goal
            <textarea
              aria-label="Goal"
              rows={3}
              value={goal}
              onChange={(event) => setGoal(event.target.value)}
              required
            />
          </label>
          <div>
            <span>Base branch</span>
            <Select
              label="Base branch"
              value={branch || "Select branch"}
              disabled={!branches?.branches.length}
              options={branches?.branches.map(({ name }) => name) ?? []}
              onChange={setBranch}
            />
          </div>
          <section className={styles.formSection} aria-label="Crew">
            <h2>Crew</h2>
            <div className={styles.actions}>
              <Select
                label="Saved crew"
                value={crewId}
                options={["", ...crews.map(({ id }) => id)]}
                format={(id) =>
                  (() => {
                    const saved = crews.find((item) => item.id === id);
                    if (!saved) return "Custom";
                    const roles = [
                      saved.crew.planner,
                      ...saved.crew.implementers,
                      ...(saved.crew.reviewer ? [saved.crew.reviewer] : []),
                    ];
                    return (
                      saved.name +
                      (roles.some((role) => !role.adapterId)
                        ? " (incomplete)"
                        : "")
                    );
                  })()
                }
                onChange={(id) => {
                  setCrewId(id);
                  setRequireAgentChoice(Boolean(id));
                  setDraft(crews.find((item) => item.id === id)?.crew ?? crew);
                }}
              />
              <MissionButton
                command="missions.crews.prompt"
                label="Save Crew…"
                action={() =>
                  setSaveName(crews.find(({ id }) => id === crewId)?.name ?? "")
                }
              />
              {crewId && (
                <ShareButton
                  item={() => ({
                    kind: "crew",
                    name: crews.find(({ id }) => id === crewId)?.name ?? "Crew",
                    data: exportCrew(crew, stackStore.getState().accounts),
                  })}
                />
              )}
              <MissionButton
                command="missions.crews.delete"
                label="Delete Crew"
                action={deleteCrew}
                disabled={!crewId}
              />
            </div>
            <div className={styles.option}>
              <span>Write tasks myself</span>
              <Switch
                label="Write tasks myself"
                checked={!!tasks}
                onChange={(on) =>
                  setTasks(
                    on
                      ? [
                          {
                            key: "t1",
                            title: "",
                            description: "",
                            dependsOn: [],
                            files: [],
                            spec: emptySpec(),
                          },
                        ]
                      : undefined,
                  )
                }
              />
            </div>
            {tasks ? (
              <section aria-label="Mission tasks">
                <p className={styles.muted}>
                  No planner runs: these tasks are the plan.
                </p>
                <PlanEditor
                  id="missions.form"
                  draft={tasks}
                  setDraft={(change) => setTasks((old) => change(old ?? []))}
                  adapters={adapters}
                />
              </section>
            ) : (
              <RoleEditor
                label="Planner"
                value={crew.planner}
                adapters={adapters}
                change={(planner) => update({ ...crew, planner })}
              />
            )}
            {crew.implementers.map((entry, index) => (
              <div key={index}>
                <RoleEditor
                  label={`Implementer ${index + 1}`}
                  value={entry}
                  adapters={adapters}
                  editing
                  change={(value) =>
                    update({
                      ...crew,
                      implementers: crew.implementers.map((item, i) =>
                        i === index ? value : item,
                      ),
                    })
                  }
                />
                {crew.implementers.length > 1 && (
                  <MissionButton
                    command={`missions.implementer.remove.${index}`}
                    label={`Remove implementer ${index + 1}`}
                    size="sm"
                    action={() =>
                      update({
                        ...crew,
                        implementers: crew.implementers.filter(
                          (_, i) => i !== index,
                        ),
                      })
                    }
                  />
                )}
              </div>
            ))}
            <MissionButton
              command="missions.implementer.add"
              label="Add implementer"
              size="sm"
              disabled={crew.implementers.length >= 4}
              action={() =>
                update({
                  ...crew,
                  implementers: [
                    ...crew.implementers,
                    missionRole(editorAdapter, true),
                  ],
                })
              }
            />
            <div className={styles.option}>
              <span>Reviewer</span>
              <Switch
                label="Reviewer"
                checked={!!crew.reviewer}
                onChange={(on) =>
                  update({
                    ...crew,
                    reviewer: on ? missionRole(first, false) : null,
                  })
                }
              />
            </div>
            {crew.reviewer && (
              <RoleEditor
                label="Reviewer"
                value={crew.reviewer}
                adapters={adapters}
                change={(reviewer) => update({ ...crew, reviewer })}
              />
            )}
          </section>
          {missionOptions.fields}
          {(preflight.length > 0 || error) && (
            <section
              aria-label="Mission requirements"
              className={styles.notice}
            >
              <h2>Mission requirements</h2>
              {preflight.map((problem) => (
                <p key={problem}>{problem}</p>
              ))}
              {error && <p role="alert">{error}</p>}
            </section>
          )}
          <Button
            type="button"
            disabled={
              !goal.trim() ||
              missionOptions.invalid ||
              !crew.planner.adapterId ||
              crew.implementers.some(({ adapterId }) => !adapterId)
            }
            onClick={() => setShareWorkflow(true)}
          >
            Save as Workflow…
          </Button>
          <Button type="submit" variant="primary" disabled={disabled}>
            {busy ? "Starting Mission…" : "Start Mission"}
          </Button>
        </form>
        {shareWorkflow && (
          <SaveWorkflowDialog
            goal={goal}
            crew={crew}
            options={missionOptions.options}
            close={() => setShareWorkflow(false)}
          />
        )}
        {saveName !== undefined && (
          <ModalFrame label="Save Crew" cancel={() => setSaveName(undefined)}>
            <form
              className={styles.modal}
              onSubmit={(event) => {
                event.preventDefault();
                saveCrew();
              }}
            >
              <h2>Save Crew</h2>
              <TextInput
                aria-label="Crew name"
                data-initial-focus=""
                value={saveName}
                onChange={(event) => setSaveName(event.target.value)}
              />
              {error && (
                <p role="alert" className={styles.error}>
                  {error}
                </p>
              )}
              <Button
                type="submit"
                variant="primary"
                disabled={!saveName.trim()}
              >
                Save Crew
              </Button>
            </form>
          </ModalFrame>
        )}
      </div>
    </div>
  );
}
