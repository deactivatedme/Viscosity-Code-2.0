import { useEffect, useState } from "react";
import { ArrowDown, ArrowUp, X } from "lucide-react";
import {
  Button,
  IconButton,
  TextInput,
} from "../../design/primitives/controls";
import {
  SegmentedControl,
  Select,
  Switch,
} from "../../design/primitives/settingsControls";
import type { RoutingMode } from "../../protocol/generated/RoutingMode";
import type { RoutingPolicy } from "../../protocol/generated/RoutingPolicy";
import type { TaskKind } from "../../protocol/generated/TaskKind";
import { HostError } from "../../host/connection";
import { workspaceStore } from "../workspace/workspaceStore";
import { useStackCommand } from "./commands";
import {
  addOverride,
  defaultPolicy,
  limitValue,
  modeExplanation,
  modeTitle,
  move,
  removeOverride,
  tasks,
  taskTitle,
} from "./routingModel";
import { stackStore } from "./StackUI";
import type { StackUI } from "./StackUI";
import styles from "./stack.module.css";

type Tool = { id: string; name: string; available: boolean; state: string };
function OrderItem({
  tool,
  index,
  length,
  shift,
}: {
  tool: Tool;
  index: number;
  length: number;
  shift(offset: number): void;
}) {
  const up = useStackCommand(
    "routing.order." + tool.id + ".up",
    "Move up",
    () => shift(-1),
    index === 0,
  );
  const down = useStackCommand(
    "routing.order." + tool.id + ".down",
    "Move down",
    () => shift(1),
    index === length - 1,
  );
  return (
    <li className={styles.orderRow}>
      <span>{tool.name}</span>
      <IconButton
        label={`Move ${tool.name} up`}
        size="sm"
        disabled={index === 0}
        onClick={up}
      >
        <ArrowUp size={12} />
      </IconButton>
      <IconButton
        label={`Move ${tool.name} down`}
        size="sm"
        disabled={index === length - 1}
        onClick={down}
      >
        <ArrowDown size={12} />
      </IconButton>
    </li>
  );
}
function OverrideItem({
  task,
  tool,
  remove,
}: {
  task: TaskKind;
  tool: Tool;
  remove(): void;
}) {
  const dismiss = useStackCommand(
    "routing.override." + task + "." + tool.id,
    "Remove agent",
    remove,
  );
  return (
    <span className={styles.orderRow}>
      {tool.name}
      <IconButton
        label={`Remove ${tool.name} from ${taskTitle[task]}`}
        size="sm"
        onClick={dismiss}
      >
        <X size={12} />
      </IconButton>
    </span>
  );
}
function LimitsEditor({
  policy,
  change,
}: {
  policy: RoutingPolicy;
  change(value: RoutingPolicy): void;
}) {
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [draft, setDraft] = useState<
    Partial<Record<"dailyUsd" | "monthlyUsd", string>>
  >({});
  return (
    <fieldset className={styles.policyGroup}>
      <legend>Spending limits</legend>
      {(
        [
          ["dailyUsd", "Daily limit (USD)"],
          ["monthlyUsd", "Monthly limit (USD)"],
        ] as const
      ).map(([key, label]) => (
        <label key={key}>
          {label}
          <TextInput
            aria-label={label}
            type="number"
            min="0"
            step="any"
            placeholder="No limit"
            value={draft[key] ?? policy.spending[key]?.toString() ?? ""}
            onChange={(event) => {
              const text = event.target.value;
              setDraft((old) => ({ ...old, [key]: text }));
              try {
                const value = limitValue(text);
                change({
                  ...policy,
                  spending: { ...policy.spending, [key]: value },
                });
                setErrors((old) => ({ ...old, [key]: "" }));
              } catch (error) {
                setErrors((old) => ({
                  ...old,
                  [key]: HostError.from(error).message,
                }));
              }
            }}
          />
          {errors[key] && (
            <small role="alert" className={styles.error}>
              {errors[key]}
            </small>
          )}
        </label>
      ))}
      <p className={styles.muted}>
        Limits apply to metered API accounts and rely on reported or estimated
        cost. Leave a field empty for no limit.
      </p>
    </fieldset>
  );
}

export function RoutingPanel({ ui }: { ui: StackUI }) {
  const workspace = workspaceStore((state) => state.workspace);
  const { adapters, accounts } = stackStore();
  const [scopeChoice, setScope] = useState<"user" | "workspace">("user");
  const scope =
    scopeChoice === "workspace" && workspace
      ? `workspace:${workspace.id}`
      : "user";
  const [loaded, setLoaded] = useState<{
    scope: string;
    policy: RoutingPolicy;
  }>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState(false);
  const policy = loaded?.scope === scope ? loaded.policy : defaultPolicy;
  useEffect(() => {
    let live = true;
    void ui.host
      .call("routing.getPolicy", { scope })
      .then((policy) => {
        if (live) {
          setLoaded({ scope, policy });
          setError("");
          setSaved(false);
        }
      })
      .catch((error: unknown) => {
        if (live) setError(HostError.from(error).message);
      });
    return () => {
      live = false;
    };
  }, [ui, scope]);
  function change(policy: RoutingPolicy) {
    setLoaded({ scope, policy });
    setSaved(false);
  }
  const save = useStackCommand(
    "routing.save",
    "Save Routing Policy",
    async () => {
      setBusy(true);
      setError("");
      setSaved(false);
      try {
        await ui.host.call("routing.setPolicy", { scope, policy });
        setSaved(true);
      } catch (error) {
        setError(HostError.from(error).message);
      } finally {
        setBusy(false);
      }
    },
    loaded?.scope !== scope || busy,
  );

  const tools = new Map(
    adapters.map(({ descriptor, status }) => [
      descriptor.id,
      {
        id: descriptor.id,
        name: descriptor.name,
        available: status.installed,
        state: status.installed ? "Installed" : "Not installed",
      },
    ]),
  );
  for (const account of accounts)
    tools.set("api:" + account.id, {
      id: "api:" + account.id,
      name: account.alias,
      available: account.enabled,
      state: account.enabled ? "Enabled" : "Disabled",
    });
  const tool = (id: string): Tool =>
    tools.get(id) ?? { id, name: id, available: false, state: "Unavailable" };
  const available = [...tools.values()]
    .filter((t) => t.available)
    .sort((a, b) => a.name.localeCompare(b.name));
  const order = [
    ...new Set([...policy.order, ...available.map(({ id }) => id)]),
  ].filter((id) => tool(id).available);
  const inactive = [...new Set([...policy.order, ...tools.keys()])]
    .map(tool)
    .filter((t) => !t.available);
  return (
    <section className={styles.section} aria-label="Routing">
      <header>
        <h2>Routing</h2>
        <SegmentedControl<"user" | "workspace">
          label="Routing scope"
          value={scopeChoice}
          choices={[
            { label: "User", value: "user" },
            { label: "Workspace", value: "workspace", disabled: !workspace },
          ]}
          onChange={setScope}
        />
      </header>
      <div className={styles.routingGrid}>
        <fieldset className={styles.policyGroup}>
          <legend>Recommendation mode</legend>
          <Select
            label="Routing mode"
            value={policy.mode}
            options={Object.keys(modeTitle)}
            format={(id) => modeTitle[id as RoutingMode]}
            onChange={(id) => change({ ...policy, mode: id as RoutingMode })}
          />
          <p className={styles.muted}>{modeExplanation[policy.mode]}</p>
          <h3>Preferred order</h3>
          <ol>
            {order.map((id, i) => (
              <OrderItem
                key={id}
                tool={tool(id)}
                index={i}
                length={order.length}
                shift={(offset) =>
                  change({
                    ...policy,
                    order: [
                      ...move(order, id, offset),
                      ...policy.order.filter((id) => !tool(id).available),
                    ],
                  })
                }
              />
            ))}
          </ol>
          {!!inactive.length && (
            <ul className={styles.muted}>
              {inactive.map((t) => (
                <li key={t.id}>
                  {t.name} · {t.state}
                </li>
              ))}
            </ul>
          )}
        </fieldset>
        <fieldset className={styles.policyGroup}>
          <legend>Per-task overrides</legend>
          {tasks.map((task) => {
            const list = policy.perTask[task] ?? [];
            const choices = available.filter(({ id }) => !list.includes(id));
            return (
              <div key={task}>
                <h3>{taskTitle[task]}</h3>
                <div className={styles.actions}>
                  {list.map((id) => (
                    <OverrideItem
                      key={id}
                      task={task}
                      tool={tool(id)}
                      remove={() => change(removeOverride(policy, task, id))}
                    />
                  ))}
                </div>
                <Select
                  label={`Add ${task} agent`}
                  value=""
                  options={choices.map(({ id }) => id)}
                  disabled={!choices.length}
                  format={(id) => (id ? tool(id).name : "Add agent")}
                  onChange={(id) => change(addOverride(policy, task, id))}
                />
              </div>
            );
          })}
        </fieldset>
        <fieldset className={styles.policyGroup}>
          <legend>Fallback offers</legend>
          <div className={styles.option}>
            Offer to switch agents after a provider error
            <Switch
              label="Offer to switch agents after a provider error"
              checked={policy.fallback.offer}
              onChange={(offer) =>
                change({ ...policy, fallback: { ...policy.fallback, offer } })
              }
            />
          </div>
          <div className={styles.option}>
            Include metered API accounts in those offers
            <Switch
              label="Include metered API accounts in those offers"
              checked={policy.fallback.allowMetered}
              onChange={(allowMetered) =>
                change({
                  ...policy,
                  fallback: { ...policy.fallback, allowMetered },
                })
              }
            />
          </div>
        </fieldset>
        <LimitsEditor key={scope} policy={policy} change={change} />
      </div>
      {error && (
        <p className={styles.error} role="alert">
          {error}
        </p>
      )}
      <div className={styles.actions}>
        <Button
          size="sm"
          variant="primary"
          onClick={save}
          disabled={loaded?.scope !== scope || busy}
        >
          Save Routing Policy
        </Button>
        {saved && <span role="status">Routing policy saved.</span>}
      </div>
    </section>
  );
}
