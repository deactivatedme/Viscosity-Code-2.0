import { useSetting } from "../settings/settingsStore";
import { visibleAdapters } from "../agents/catalog";
import { toolName } from "../agents/defaultAdapter";
import { UsagePanel } from "./UsagePanel";
import { RoutingPanel } from "./RoutingPanel";
import { ArrowDown, ArrowUp, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import type { ComponentProps } from "react";
import { Button, IconButton } from "../../design/primitives/controls";
import { Switch } from "../../design/primitives/settingsControls";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import { useStackCommand } from "./commands";
import { showError } from "../../shell/toasts";
import { AccountForm } from "./AccountForm";
import { authName, modelPrice, statusName, unavailable } from "./model";
import { stackStore } from "./StackUI";
import type { StackUI } from "./StackUI";
import styles from "./stack.module.css";

function Action({
  command,
  label,
  action,
  disabled,
  ...props
}: ComponentProps<typeof Button> & {
  command: string;
  label: string;
  action: () => void | Promise<void>;
}) {
  const click = useStackCommand(command, label, action, disabled);
  return (
    <Button size="sm" {...props} disabled={disabled} onClick={click}>
      {label}
    </Button>
  );
}
const dot = (state: string | undefined) => (
  <i
    className={styles.dot}
    data-state={state ?? "unchecked"}
    aria-hidden="true"
  />
);

export function StackSidebar() {
  const accounts = stackStore((state) => state.accounts);
  return (
    <section aria-label="Stack accounts" className={styles.sidebar}>
      <h2>API accounts</h2>
      {accounts.map((a) => (
        <div key={a.id} className={styles.sideAccount}>
          {dot(a.status?.state)}
          <span>{a.alias}</span>
        </div>
      ))}
    </section>
  );
}
function Tools({ ui }: { ui: StackUI }) {
  const { adapters, limits } = stackStore();
  const showCli = useSetting("agents.showCliIntegrations");
  const groups = new Map<string, typeof adapters>();
  for (const item of visibleAdapters(adapters, showCli).filter(
    ({ descriptor }) => descriptor.kind !== "http-api",
  )) {
    const name = toolName(item.descriptor.id, item.descriptor.name);
    groups.set(name, [...(groups.get(name) ?? []), item]);
  }
  const refresh = useStackCommand(
    "stack.refresh",
    "Refresh tools and accounts",
    () => ui.refresh(),
  );
  return (
    <section aria-label="Installed agent tools" className={styles.section}>
      <header>
        <h2>Installed agent tools</h2>
        <IconButton
          label="Refresh tools and accounts"
          size="sm"
          onClick={refresh}
        >
          <RefreshCw size={14} />
        </IconButton>
      </header>
      {!adapters.length && (
        <p className={styles.muted}>Checking installed tools…</p>
      )}
      <div className={styles.tools}>
        {[...groups].map(([name, items]) => (
          <section key={name} aria-label={name}>
            <h3>{name}</h3>
            {items.map((item) => {
              const { descriptor, status } = item;
              const auth =
                status.auth.state === "authenticated"
                  ? "Signed in"
                  : status.auth.state === "unauthenticated"
                    ? "Signed out"
                    : unavailable;
              const rate =
                descriptor.id === "claude-code"
                  ? limits.find((item) => item.adapterId === descriptor.id)
                  : undefined;
              return (
                <article key={descriptor.id}>
                  <h3>
                    {descriptor.name}{" "}
                    <span className={styles.muted}>
                      {descriptor.kind === "acp" ? "ACP" : "CLI"}
                    </span>
                  </h3>
                  <p>
                    {status.version ??
                      (status.installed
                        ? unavailable
                        : descriptor.npmPackage
                          ? "Adapter not installed"
                          : "Not installed")}{" "}
                    · {auth}
                    {status.auth.plan ? ` · ${status.auth.plan}` : ""}
                  </p>
                  <p className={styles.muted}>
                    {descriptor.note ??
                      `Sign-in is handled by ${descriptor.name} itself.`}
                  </p>
                  <p className={styles.muted}>
                    {rate
                      ? `Quota: ${rate.window ?? unavailable} · ${rate.status} · resets ${rate.resetsAt === null ? unavailable : new Date(rate.resetsAt * 1000).toLocaleString()} · ${rate.utilization === null ? unavailable : `${Math.round(rate.utilization * 100)}%`} · reported by Claude Code`
                      : `Quota: ${unavailable}`}
                  </p>
                  {!status.installed && descriptor.npmPackage && (
                    <>
                      {status.problems.map((problem) => (
                        <p key={problem}>{problem}</p>
                      ))}
                      <Action
                        command={`stack.install.${descriptor.id}`}
                        label="Install in Terminal"
                        disabled={!ui.canSignIn()}
                        action={() => ui.installAdapter(item)}
                      />
                    </>
                  )}
                  {status.installed &&
                    (descriptor.kind === "native-cli" ||
                      [
                        "cursor-acp",
                        "antigravity-acp",
                        "devin-acp",
                        "opencode-acp",
                        "grok-acp",
                      ].includes(descriptor.id)) && (
                      <Action
                        command={`stack.signin.${descriptor.id}`}
                        label="Sign In in Terminal"
                        disabled={!ui.canSignIn()}
                        action={() => ui.signIn(item)}
                      />
                    )}
                </article>
              );
            })}
          </section>
        ))}
      </div>
    </section>
  );
}
function Row({
  ui,
  account,
  index,
  last,
  edit,
}: {
  ui: StackUI;
  account: ProviderAccount;
  index: number;
  last: number;
  edit(): void;
}) {
  const { providers, checking, models, secretStore, unpriced } = stackStore();
  const provider = providers.find((p) => p.id === account.provider);
  const id = account.id;
  const [expanded, setExpanded] = useState(false);
  const enabled = useStackCommand(
    `stack.${id}.enabled`,
    account.enabled ? "Disable account" : "Enable account",
    () => ui.update({ id, enabled: !account.enabled }),
  );
  const moveUp = useStackCommand(
    `stack.${id}.up`,
    "Move account up",
    () => ui.move(id, -1),
    index === 0,
  );
  const moveDown = useStackCommand(
    `stack.${id}.down`,
    "Move account down",
    () => ui.move(id, 1),
    index === last,
  );
  const switchModels = useStackCommand(
    `stack.${id}.models`,
    "Models",
    async () => {
      setExpanded(!expanded);
      if (!expanded) await ui.models(id);
    },
  );
  return (
    <>
      <tr>
        <td>
          <strong>{account.alias}</strong>
          <small>{provider?.name ?? account.provider}</small>
          {account.baseUrl !== provider?.defaultBaseUrl && (
            <small className={styles.endpoint}>{account.baseUrl}</small>
          )}
        </td>
        <td>
          {account.authMethod === "api_key" &&
          secretStore?.backend.startsWith("Process memory")
            ? "API key in process memory"
            : authName[account.authMethod]}
          {account.envVar && (
            <small>
              <code>{account.envVar}</code>
            </small>
          )}
        </td>
        <td>{account.metered ? "Yes" : "No"}</td>
        <td>
          {dot(account.status?.state)}{" "}
          {checking[id]
            ? "Checking…"
            : account.status
              ? statusName[account.status.state]
              : unavailable}
          {account.status && (
            <small>
              {new Date(account.status.checkedAt).toLocaleTimeString()}
              {account.provider === "devin"
                ? ` · organisation ${account.orgId ?? "not set"}`
                : ` · ${account.status.modelCount ?? unavailable} models`}
            </small>
          )}
          {account.status?.message && <small>{account.status.message}</small>}
          {account.metered && unpriced.includes(id) && (
            <small className={styles.warn}>
              Spending limits cannot be enforced: the provider does not report
              prices.
            </small>
          )}
        </td>
        <td>
          <div className={styles.priority}>
            <span>{account.priority}</span>
            <IconButton
              label={`Move ${account.alias} up`}
              disabled={index === 0}
              size="sm"
              onClick={moveUp}
            >
              <ArrowUp size={12} />
            </IconButton>
            <IconButton
              label={`Move ${account.alias} down`}
              disabled={index === last}
              size="sm"
              onClick={moveDown}
            >
              <ArrowDown size={12} />
            </IconButton>
          </div>
        </td>
        <td>
          <Switch
            label={`Enable ${account.alias}`}
            checked={account.enabled}
            onChange={enabled}
          />
        </td>
        <td>
          <div className={styles.actions}>
            <Action
              command={`stack.${id}.check`}
              label="Check Connection"
              disabled={checking[id]}
              action={() => ui.check(id)}
            />
            {account.provider !== "devin" && (
              <Button size="sm" aria-expanded={expanded} onClick={switchModels}>
                Models
              </Button>
            )}
            <Action command={`stack.${id}.edit`} label="Edit" action={edit} />
            <Action
              command={`stack.${id}.delete`}
              label="Delete"
              action={() => ui.remove(account)}
            />
          </div>
        </td>
      </tr>
      {expanded && (
        <tr>
          <td colSpan={7}>
            <div
              className={styles.models}
              aria-label={`${account.alias} models`}
            >
              {!models[id]?.length ? (
                <p>{unavailable}</p>
              ) : (
                models[id].map((model) => (
                  <section key={model.modelId}>
                    <strong>{model.displayName ?? model.modelId}</strong>
                    <code>{model.modelId}</code>
                    <span>
                      Context:{" "}
                      {model.contextWindow?.toLocaleString() ?? unavailable}
                    </span>
                    <span>
                      Input:{" "}
                      {modelPrice(model.inputPricePerMtok, model.priceSource)}
                    </span>
                    <span>
                      Output:{" "}
                      {modelPrice(model.outputPricePerMtok, model.priceSource)}
                    </span>
                  </section>
                ))
              )}
            </div>
          </td>
        </tr>
      )}
    </>
  );
}

export function StackPanel({ ui }: { ui: StackUI }) {
  const { accounts, providers, secretStore } = stackStore();
  const [form, setForm] = useState<"new" | ProviderAccount>();
  useEffect(() => {
    void ui.refresh().catch(showError);
  }, [ui]);
  return (
    <div className={styles.content} aria-label="Subscription Stack">
      <h1>Subscription Stack</h1>
      {secretStore && !secretStore.available && (
        <p className={styles.banner} role="status">
          {secretStore.reason} API-key accounts require an available secret
          store. You can still add an environment-variable account.
        </p>
      )}
      <Tools ui={ui} />
      <section className={styles.section} aria-label="API accounts">
        <header>
          <h2>API accounts</h2>
          <Action
            command="stack.add"
            label="Add Account"
            variant="primary"
            disabled={!providers.length}
            action={() => setForm("new")}
          />
        </header>
        <div className={styles.tableScroll}>
          <table>
            <thead>
              <tr>
                {[
                  "Account",
                  "Authentication",
                  "Metered",
                  "Connection",
                  "Priority",
                  "Enabled",
                  "Actions",
                ].map((name) => (
                  <th key={name}>{name}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {accounts.map((account, index) => (
                <Row
                  key={account.id}
                  account={account}
                  index={index}
                  last={accounts.length - 1}
                  ui={ui}
                  edit={() => setForm(account)}
                />
              ))}
            </tbody>
          </table>
        </div>
        {!accounts.length && <p className={styles.muted}>No API accounts.</p>}
      </section>
      <UsagePanel ui={ui} />
      <RoutingPanel ui={ui} />
      <footer>
        API integrations are implemented from the providers’ documentation and
        have not yet been verified against the live services in this build.
      </footer>
      {form && (
        <AccountForm
          ui={ui}
          account={form === "new" ? undefined : form}
          close={() => setForm(undefined)}
        />
      )}
    </div>
  );
}
