import { useSetting } from "../settings/settingsStore";
import { visibleAdapters } from "../agents/catalog";
import { contributed, extensions } from "../extensions/contributions";
import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { Select } from "../../design/primitives/settingsControls";
import { confirm } from "../../design/primitives/Dialog";
import type { HostConnection } from "../../host/connection";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { EnvironmentProfile } from "../../protocol/generated/EnvironmentProfile";
import type { ShellInfo } from "../../protocol/generated/ShellInfo";
import { showError } from "../../shell/toasts";
import { words } from "../missions/model";
import { quote } from "../missions/MissionOptionsEditor";
import {
  settingsStore,
  setSetting,
  type Scope,
} from "../settings/settingsStore";
import {
  environmentName,
  relativeDirectory,
  templates,
  validProfiles,
} from "./model";
import { readProfiles, saveProfiles } from "./settings";
import styles from "./environment.module.css";

type Template = keyof typeof templates;

export function EnvironmentSettings({
  host,
  scope,
}: {
  host: HostConnection;
  scope: Scope;
}) {
  const target = settingsStore((state) =>
    scope === "user" ? state.user : state.workspace,
  );
  const user = settingsStore((state) => state.user);
  const profiles = readProfiles(
    target["environments.profiles"] ?? user["environments.profiles"],
  );
  const active = target["environments.active"] ?? user["environments.active"];
  const [shells, setShells] = useState<ShellInfo[]>([]);
  const [agents, setAgents] = useState<AgentAdapterInfo[]>([]);
  const showCli = useSetting("agents.showCliIntegrations");
  const [template, setTemplate] = useState("Empty");
  const provided = contributed(
    extensions((state) => state.manifests),
    "environmentTemplates",
  ).flatMap(({ extension, item }) =>
    readProfiles([item]).map((profile) => ({
      profile,
      key: `extension:${extension.id}:${profile.id}`,
      source: extension.name,
    })),
  );
  const [draft, setDraft] = useState<EnvironmentProfile>();
  useEffect(() => {
    void host
      .call("pty.shells", {})
      .then(({ shells }) => setShells(shells))
      .catch(showError);
    void host
      .call("agents.adapters", {})
      .then(({ adapters }) => setAgents(adapters))
      .catch(showError);
  }, [host]);

  async function remove(profile: EnvironmentProfile) {
    const result = await confirm({
      title: `Delete ${profile.name}?`,
      body: "The profile and its task definitions will be removed.",
      actions: [
        { id: "delete", label: "Delete" },
        { id: "cancel", label: "Cancel" },
      ],
      cancelId: "cancel",
    });
    if (result !== "delete") return;
    await saveProfiles(
      profiles.filter(({ id }) => id !== profile.id),
      scope,
    );
    if (active === profile.id)
      await setSetting("environments.active", "", scope);
  }

  return (
    <section className={styles.section} aria-label="Environment profiles">
      <div className={styles.row}>
        <Select
          label="Starter template"
          value={template}
          options={[
            ...Object.keys(templates),
            ...provided.map(({ key }) => key),
          ]}
          onChange={setTemplate}
          format={(id) => {
            const match = provided.find(({ key }) => key === id);
            return match ? `${match.profile.name} · ${match.source}` : id;
          }}
        />
        <Button
          variant="primary"
          onClick={() => {
            const selected = provided.find(
              ({ key }) => key === template,
            )?.profile;
            const id = crypto.randomUUID();
            if (selected) {
              setDraft({
                ...selected,
                id,
                tasks: selected.tasks?.map((task) => ({
                  ...task,
                  id: crypto.randomUUID(),
                })),
              });
            } else {
              setDraft({
                id,
                name: template === "Empty" ? "" : template,
                tasks: (templates[template as Template] ?? []).map(
                  ([label, argv, kind]) => ({
                    id: crypto.randomUUID(),
                    label,
                    argv,
                    kind,
                  }),
                ),
              });
            }
          }}
        >
          Add Profile
        </Button>
      </div>
      {profiles.map((profile) => (
        <div key={profile.id} className={styles.row}>
          <strong>{profile.name}</strong>
          <Button
            size="sm"
            disabled={active === profile.id}
            onClick={() =>
              void setSetting("environments.active", profile.id, scope).catch(
                showError,
              )
            }
          >
            {active === profile.id ? "Active" : "Set Active"}
          </Button>
          <Button size="sm" onClick={() => setDraft(profile)}>
            Edit
          </Button>
          <Button
            size="sm"
            onClick={() =>
              setDraft({
                ...profile,
                id: crypto.randomUUID(),
                name: profile.name + " copy",
              })
            }
          >
            Duplicate
          </Button>
          <Button
            size="sm"
            onClick={() => void remove(profile).catch(showError)}
          >
            Delete
          </Button>
        </div>
      ))}
      {draft && (
        <ProfileForm
          key={draft.id}
          draft={draft}
          shells={shells}
          agents={visibleAdapters(agents, showCli)}
          cancel={() => setDraft(undefined)}
          save={async (profile) => {
            await saveProfiles(
              profiles.some(({ id }) => id === profile.id)
                ? profiles.map((old) => (old.id === profile.id ? profile : old))
                : [...profiles, profile],
              scope,
            );
            setDraft(undefined);
          }}
        />
      )}
    </section>
  );
}

const kinds = ["build", "test", "lint", "other"] as const;

function ProfileForm({
  draft,
  shells,
  agents,
  cancel,
  save,
}: {
  draft: EnvironmentProfile;
  shells: ShellInfo[];
  agents: AgentAdapterInfo[];
  cancel(): void;
  save(profile: EnvironmentProfile): Promise<void>;
}) {
  const [name, setName] = useState(draft.name);
  const [shell, setShell] = useState(draft.shellId ?? "");
  const [agent, setAgent] = useState(draft.preferredAgent ?? "");
  const [cwd, setCwd] = useState(draft.cwd ?? "");
  const [env, setEnv] = useState(Object.entries(draft.env ?? {}));
  const [tasks, setTasks] = useState(
    (draft.tasks ?? []).map((task) => ({
      ...task,
      command: task.argv.map(quote).join(" "),
    })),
  );
  const [error, setError] = useState<string>();

  function editTask(index: number, patch: Partial<(typeof tasks)[number]>) {
    setTasks(
      tasks.map((item, at) => (at === index ? { ...item, ...patch } : item)),
    );
  }

  async function submit() {
    try {
      if (
        !relativeDirectory(cwd) ||
        new Set(env.map(([key]) => key)).size !== env.length ||
        env.some(([key]) => !environmentName.test(key))
      )
        throw new Error(
          "Use a workspace-relative directory and unique environment variable names.",
        );
      const profile = {
        id: draft.id,
        name: name.trim(),
        ...(shell && { shellId: shell }),
        ...(agent && { preferredAgent: agent }),
        ...(cwd && { cwd }),
        env: Object.fromEntries(env),
        tasks: tasks.map(({ command, cwd, id, label, kind }) => ({
          id,
          label,
          kind,
          ...(cwd && { cwd }),
          argv: words(command),
        })),
      };
      if (!validProfiles([profile]))
        throw new Error(
          "Name the profile and give each task a label and command.",
        );
      await save(profile);
    } catch (message) {
      setError(message instanceof Error ? message.message : String(message));
    }
  }

  return (
    <form
      className={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <label>
        Profile name{" "}
        <TextInput
          aria-label="Profile name"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </label>
      <label>
        Working directory{" "}
        <TextInput
          aria-label="Working directory"
          value={cwd}
          onChange={(event) => setCwd(event.target.value)}
        />
      </label>
      <Select
        label="Profile shell"
        value={shell}
        options={["", ...shells.map(({ id }) => id)]}
        format={(id) =>
          shells.find((item) => item.id === id)?.name ?? (id || "Default shell")
        }
        onChange={setShell}
      />
      <Select
        label="Preferred agent"
        value={agent}
        options={[
          "",
          ...agents
            .filter(({ status }) => status.installed)
            .map(({ descriptor }) => descriptor.id),
        ]}
        format={(id) =>
          agents.find(({ descriptor }) => descriptor.id === id)?.descriptor
            .name ??
          (id || "No preference")
        }
        onChange={setAgent}
      />
      <h2>Environment variables</h2>
      {env.map(([key, value], index) => (
        <div className={styles.row} key={index}>
          <TextInput
            aria-label={`Variable name ${index + 1}`}
            value={key}
            onChange={(event) =>
              setEnv(
                env.map((entry, at) =>
                  at === index ? [event.target.value, entry[1]] : entry,
                ),
              )
            }
          />
          <TextInput
            aria-label={`Variable value ${index + 1}`}
            value={value}
            onChange={(event) =>
              setEnv(
                env.map((entry, at) =>
                  at === index ? [entry[0], event.target.value] : entry,
                ),
              )
            }
          />
          <Button
            size="sm"
            type="button"
            onClick={() => setEnv(env.filter((_, at) => at !== index))}
          >
            Remove
          </Button>
        </div>
      ))}
      <Button type="button" onClick={() => setEnv([...env, ["", ""]])}>
        Add Variable
      </Button>
      <h2>Tasks</h2>
      {tasks.map((task, index) => (
        <fieldset className={styles.form} key={task.id}>
          <TextInput
            aria-label={`Task label ${index + 1}`}
            placeholder="Label"
            value={task.label}
            onChange={(event) => editTask(index, { label: event.target.value })}
          />
          <Select
            label={`Task kind ${index + 1}`}
            options={kinds}
            value={task.kind ?? "other"}
            onChange={(kind) =>
              editTask(index, { kind: kinds.find((item) => item === kind) })
            }
          />
          <TextInput
            aria-label={`Task command ${index + 1}`}
            placeholder="Command and arguments"
            value={task.command}
            onChange={(event) =>
              editTask(index, { command: event.target.value })
            }
          />
          <TextInput
            aria-label={`Task directory ${index + 1}`}
            placeholder="Working directory"
            value={task.cwd ?? ""}
            onChange={(event) => editTask(index, { cwd: event.target.value })}
          />
          <Button
            type="button"
            size="sm"
            onClick={() => setTasks(tasks.filter((_, at) => at !== index))}
          >
            Remove Task
          </Button>
        </fieldset>
      ))}
      <Button
        type="button"
        onClick={() =>
          setTasks([
            ...tasks,
            {
              id: crypto.randomUUID(),
              label: "",
              argv: [],
              command: "",
              kind: "other",
            },
          ])
        }
      >
        Add Task
      </Button>
      {error && (
        <p className={styles.error} role="alert">
          {error}
        </p>
      )}
      <div className={styles.row}>
        <Button type="button" onClick={cancel}>
          Cancel
        </Button>
        <Button type="submit" variant="primary">
          Save Profile
        </Button>
      </div>
    </form>
  );
}
