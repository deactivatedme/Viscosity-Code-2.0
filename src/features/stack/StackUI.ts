import { create } from "zustand";
import type { AgentAdapterInfo } from "../../protocol/generated/AgentAdapterInfo";
import type { UsageLimit } from "../../protocol/generated/UsageLimit";
import type { CodexAccount } from "../../protocol/generated/CodexAccount";
import type { ProviderAvailability } from "../../protocol/generated/ProviderAvailability";
import type { AccountCreate } from "../../protocol/generated/AccountCreate";
import type { AccountUpdate } from "../../protocol/generated/AccountUpdate";
import type { AccountModel } from "../../protocol/generated/AccountModel";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import type { SecretStoreStatus } from "../../protocol/generated/SecretStoreStatus";
import type { ProviderDescriptor } from "../../protocol/generated/ProviderDescriptor";
import { HostError } from "../../host/connection";
import type { HostConnection } from "../../host/connection";
import { confirm } from "../../design/primitives/Dialog";
import { showError } from "../../shell/toasts";
import type { AgentUI } from "../agents/AgentUI";
import { orderedAccounts } from "./model";

type State = {
  accounts: ProviderAccount[];
  providers: ProviderDescriptor[];
  adapters: AgentAdapterInfo[];
  secretStore?: SecretStoreStatus;
  models: Record<string, AccountModel[]>;
  checking: Record<string, boolean>;
  limits: UsageLimit[];
  unpriced: string[];
  usageRevision: number;
  /** The last Codex account and limit read through `codex app-server`. */
  codex?: CodexAccount;
  availability: ProviderAvailability[];
};
const initial: State = {
  accounts: [],
  providers: [],
  adapters: [],
  secretStore: undefined,
  models: {},
  checking: {},
  limits: [],
  unpriced: [],
  usageRevision: 0,
  codex: undefined,
  availability: [],
};
export const stackStore = create<State>(() => initial);
export class StackUI {
  private alive = true;
  private stops: (() => void)[];
  private requested = 0;
  constructor(
    readonly host: HostConnection,
    private agents: () => AgentUI | undefined,
    readonly openSession: (id: string, workspaceId: string) => void,
  ) {
    stackStore.setState(initial);
    this.stops = [
      host.on("accounts.changed", ({ id }) => {
        if (stackStore.getState().models[id])
          void this.models(id).catch((error: unknown) => {
            if (!this.alive) return;
            if (HostError.from(error).code !== "not_found") {
              showError(error);
              return;
            }
            stackStore.setState((state) => {
              const models = { ...state.models };
              delete models[id];
              return { models };
            });
          });
        void this.reload().catch(showError);
      }),
      host.on("agents.event", ({ event }) => {
        if (event.type === "rateLimit") void this.limits().catch(showError);
        if (event.type === "usage") void this.usageChanged().catch(showError);
      }),
    ];
    void this.reload().catch(showError);
    void this.limits().catch(showError);
    void this.host
      .call("accounts.providers", {})
      .then(({ providers }) => {
        if (this.alive) stackStore.setState({ providers });
      })
      .catch(showError);
  }
  async reload() {
    const requested = ++this.requested;
    const [{ accounts }, secretStore] = await Promise.all([
      this.host.call("accounts.list", {}),
      this.host.call("accounts.secretStore", {}),
    ]);
    if (this.alive && requested === this.requested)
      stackStore.setState({ accounts: orderedAccounts(accounts), secretStore });
  }
  async limits() {
    const { limits } = await this.host.call("usage.limits", {});
    if (this.alive) stackStore.setState({ limits });
  }
  async usageChanged() {
    if (this.alive)
      stackStore.setState((state) => ({
        usageRevision: state.usageRevision + 1,
      }));
    const { rows } = await this.host.call("usage.summary", { range: "all" });
    if (this.alive)
      stackStore.setState({
        unpriced: rows.flatMap((row) =>
          row.accountId && row.turnsWithoutCost > 0 ? [row.accountId] : [],
        ),
      });
  }
  async refresh() {
    const [{ adapters }] = await Promise.all([
      this.host.call("agents.adapters", {}),
      this.reload(),
      this.limits(),
      this.usageChanged(),
    ]);
    if (this.alive) stackStore.setState({ adapters });
    const codex = adapters.some(
      ({ descriptor, status }) =>
        (descriptor.id === "codex" || descriptor.id === "codex-acp") &&
        status.installed,
    );
    await Promise.all([this.availability(), codex && this.codexAccount()]);
  }
  async availability() {
    const { providers } = await this.host.call("usage.availability", {});
    if (this.alive) stackStore.setState({ availability: providers });
  }
  /** Starts `codex app-server` for one read of the account and its plan limits. */
  async codexAccount() {
    const codex = await this.host.call("usage.codexAccount", {});
    if (!this.alive) return;
    stackStore.setState({ codex });
    await Promise.all([this.limits(), this.availability()]);
  }
  signIn(adapter: AgentAdapterInfo) {
    return this.agents()?.signIn(adapter);
  }
  installAdapter(adapter: AgentAdapterInfo) {
    return this.agents()?.installAdapter(adapter);
  }
  canSignIn() {
    return !!this.agents();
  }
  async add(params: AccountCreate) {
    const account = await this.host.call("accounts.create", params);
    await this.reload();
    void this.check(account.id).catch(showError);
  }
  async update(params: AccountUpdate) {
    await this.host.call("accounts.update", params);
    await this.reload();
  }
  async check(id: string) {
    if (stackStore.getState().checking[id]) return;
    stackStore.setState((state) => ({
      checking: { ...state.checking, [id]: true },
    }));
    try {
      await this.host.call("accounts.check", { id });
      await this.reload();
    } finally {
      if (this.alive)
        stackStore.setState((state) => ({
          checking: { ...state.checking, [id]: false },
        }));
    }
  }
  async models(id: string) {
    const { models } = await this.host.call("accounts.models", { id });
    if (this.alive)
      stackStore.setState((state) => ({
        models: { ...state.models, [id]: models },
      }));
  }
  async remove(account: ProviderAccount) {
    if (
      (await confirm({
        title: `Delete ${account.alias}?`,
        body: "The account and its stored API key will be removed.",
        actions: [
          { id: "delete", label: "Delete Account", variant: "primary" },
          { id: "cancel", label: "Cancel" },
        ],
        cancelId: "cancel",
      })) !== "delete"
    )
      return;
    await this.host.call("accounts.delete", { id: account.id });
    await this.reload();
  }
  async move(id: string, direction: number) {
    const accounts = orderedAccounts(stackStore.getState().accounts);
    const at = accounts.findIndex((item) => item.id === id);
    if (at < 0 || !accounts[at + direction]) return;
    [accounts[at], accounts[at + direction]] = [
      accounts[at + direction],
      accounts[at],
    ];
    for (const [index, account] of accounts.entries()) {
      const priority = accounts.length - index;
      if (account.priority !== priority)
        await this.host.call("accounts.update", { id: account.id, priority });
    }
    await this.reload();
  }
  dispose() {
    this.alive = false;
    for (const stop of this.stops) stop();
    stackStore.setState(initial);
  }
}
