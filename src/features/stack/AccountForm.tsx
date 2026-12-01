import { useEffect, useState } from "react";
import { Button, TextInput } from "../../design/primitives/controls";
import { ModalFrame } from "../../design/primitives/Dialog";
import { Select, Switch } from "../../design/primitives/settingsControls";
import { HostError } from "../../host/connection";
import type { AccountAuth } from "../../protocol/generated/AccountAuth";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import { useStackCommand } from "./commands";
import { authName, checkForm, envName } from "./model";
import { stackStore } from "./StackUI";
import type { StackUI } from "./StackUI";
import styles from "./stack.module.css";

export function AccountForm({
  ui,
  account,
  close,
}: {
  ui: StackUI;
  account?: ProviderAccount;
  close(): void;
}) {
  const { providers, secretStore } = stackStore();
  const [providerId, setProvider] = useState(
    account?.provider ?? providers[0]?.id ?? "",
  );
  const [alias, setAlias] = useState(account?.alias ?? "");
  const [auth, setAuth] = useState<AccountAuth>(
    account?.authMethod ?? providers[0]?.authMethods[0] ?? "api_key",
  );
  const [env, setEnv] = useState(account?.envVar ?? "");
  const [secret, setSecret] = useState("");
  const [base, setBase] = useState(account?.baseUrl ?? "");
  const [metered, setMetered] = useState(account?.metered ?? true);
  const [plain, setPlain] = useState(account?.allowPlainHttp ?? false);
  const [org, setOrg] = useState(account?.orgId ?? "");
  const [presence, setPresence] = useState<{
    name: string;
    present: boolean;
  }>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const provider = providers.find((item) => item.id === providerId);
  const valid =
    provider &&
    checkForm({
      provider,
      alias,
      auth,
      secret,
      env,
      base,
      plain,
      editing: !!account,
    });
  const blocked = !!(
    auth === "api_key" &&
    !secretStore?.available &&
    (!account || secret)
  );
  const title = account ? "Edit Account" : "Add Account";
  const baseEditable = ["ollama", "lmstudio", "openai-compatible"].includes(
    providerId,
  );

  useEffect(() => {
    if (auth !== "env_var" || !envName.test(env)) return;
    let active = true;
    void ui.host
      .call("accounts.envVarPresent", { name: env })
      .then((present) => {
        if (active) setPresence({ name: env, present });
      })
      .catch((error: unknown) => {
        if (active) setError(HostError.from(error).message);
      });
    return () => {
      active = false;
    };
  }, [auth, env, ui]);

  async function save() {
    if (!provider || valid || blocked || busy) return;
    setBusy(true);
    setError("");
    try {
      const values = {
        alias: alias.trim(),
        secret: auth === "api_key" && secret ? secret : undefined,
        envVar: auth === "env_var" ? env : undefined,
        baseUrl: baseEditable
          ? base.trim() || provider.defaultBaseUrl || undefined
          : undefined,
        // Empty clears it on an update.
        orgId: providerId === "devin" ? org.trim() : undefined,
      };
      if (account) await ui.update({ id: account.id, ...values });
      else
        await ui.add({
          ...values,
          provider: providerId,
          authMethod: auth,
          metered,
          allowPlainHttp: plain,
        });
      setSecret("");
      close();
    } catch (error) {
      setError(HostError.from(error).message);
    } finally {
      setBusy(false);
    }
  }
  const submit = useStackCommand(
    "stack.account.save",
    title,
    save,
    !provider || !!valid || blocked || busy,
  );
  return (
    <ModalFrame label={title} cancel={close}>
      <form
        className={styles.form}
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <h2>{title}</h2>
        <div>
          <span>Provider</span>
          <Select
            label="Provider"
            value={providerId}
            disabled={!!account}
            options={providers.map(({ id }) => id)}
            format={(id) =>
              providers.find((item) => item.id === id)?.name ?? id
            }
            onChange={(id) => {
              const next = providers.find((item) => item.id === id);
              if (!next) return;
              setProvider(id);
              setAuth(next.authMethods[0]);
              setBase("");
              setPlain(false);
              setMetered(next.metered);
              setSecret("");
              setError("");
            }}
          />
        </div>
        <label>
          Alias
          <TextInput
            data-initial-focus=""
            aria-label="Alias"
            value={alias}
            onChange={(event) => setAlias(event.target.value)}
            required
          />
        </label>
        <div>
          <span>Authentication</span>
          <Select
            label="Authentication"
            value={auth}
            disabled={!!account}
            options={provider?.authMethods ?? []}
            format={(value) => authName[value as AccountAuth]}
            onChange={(value) => {
              setAuth(value as AccountAuth);
              setSecret("");
              setError("");
            }}
          />
        </div>
        {auth === "api_key" && (
          <>
            <label>
              API key
              <TextInput
                type="password"
                autoComplete="new-password"
                aria-label="API key"
                value={secret}
                placeholder={
                  account ? "Leave blank to keep the current key" : undefined
                }
                onChange={(event) => setSecret(event.target.value)}
              />
            </label>
            <p className={styles.muted}>
              Stored in {secretStore?.backend ?? "the OS credential store"}
            </p>
            {blocked && (
              <p role="alert" className={styles.error}>
                {secretStore?.reason ?? "The secret store is unavailable."}
              </p>
            )}
          </>
        )}
        {auth === "env_var" && (
          <label>
            Environment variable{" "}
            <TextInput
              aria-label="Environment variable"
              value={env}
              onChange={(event) => setEnv(event.target.value)}
            />
            {presence?.name === env && (
              <small role="status">
                {presence?.present
                  ? "Set in the host environment"
                  : "Not set in the host environment"}
              </small>
            )}
          </label>
        )}
        {providerId === "devin" && (
          <>
            <label>
              Organisation ID
              <TextInput
                aria-label="Organisation ID"
                value={org}
                placeholder="Shown in Devin's organisation settings"
                onChange={(event) => setOrg(event.target.value)}
              />
            </label>
            <p className={styles.muted}>
              Devin sessions belong to an organisation. If Devin reports the
              organisation of this key, the connection check fills it in;
              otherwise enter it here. Sessions run in Devin's cloud and are
              billed by Devin.
            </p>
          </>
        )}
        {baseEditable && (
          <label>
            Base URL
            <TextInput
              aria-label="Base URL"
              type="url"
              value={base}
              placeholder={provider?.defaultBaseUrl ?? "https://…/v1"}
              onChange={(event) => setBase(event.target.value)}
            />
          </label>
        )}
        {providerId === "openai-compatible" && (
          <>
            {!account && (
              <div className={styles.option}>
                Metered API{" "}
                <Switch
                  label="Metered API"
                  checked={metered}
                  onChange={setMetered}
                />
              </div>
            )}
            <label className={styles.option}>
              <input
                type="checkbox"
                checked={plain}
                disabled={!!account}
                onChange={(event) => setPlain(event.target.checked)}
              />
              Allow plain HTTP to this host
            </label>
            {plain && (
              <p className={styles.warn}>
                Plain HTTP sends requests and credentials without encryption.
              </p>
            )}
          </>
        )}
        {valid && alias && <p className={styles.error}>{valid}</p>}
        {error && (
          <p role="alert" className={styles.error}>
            {error}
          </p>
        )}
        <div className={styles.actions}>
          <Button onClick={close}>Cancel</Button>
          <Button
            type="submit"
            variant="primary"
            disabled={!provider || !!valid || blocked || busy}
          >
            {account ? "Save Account" : "Add Account"}
          </Button>
        </div>
      </form>
    </ModalFrame>
  );
}
