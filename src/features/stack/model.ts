import type { AccountAuth } from "../../protocol/generated/AccountAuth";
import type { AccountStatus } from "../../protocol/generated/AccountStatus";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import type { ProviderDescriptor } from "../../protocol/generated/ProviderDescriptor";

export const envName = /^[A-Za-z_][A-Za-z0-9_]*$/;
export const unavailable = "Unavailable";
export const authName: Record<AccountAuth, string> = {
  api_key: "API key in OS store",
  env_var: "Environment variable",
  none: "None",
};
export const statusName: Record<AccountStatus["state"], string> = {
  ok: "OK",
  auth_failed: "Authentication failed",
  unreachable: "Unreachable",
  error: "Error",
};

export function checkForm(form: {
  provider: ProviderDescriptor;
  alias: string;
  auth: AccountAuth;
  secret: string;
  env: string;
  base: string;
  plain: boolean;
  editing: boolean;
}) {
  if (!form.alias.trim()) return "Enter an alias.";
  if (form.auth === "env_var" && !envName.test(form.env))
    return "Enter a valid environment variable name.";
  if (form.auth === "api_key" && !form.editing && !form.secret.trim())
    return "Enter an API key.";
  const value = form.base.trim() || form.provider.defaultBaseUrl;
  if (!value) return "Enter the API base URL.";
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return "Enter a valid API base URL.";
  }
  if (url.username || url.password || url.search || url.hash)
    return "The base URL cannot contain credentials, queries, or fragments.";
  const loopback =
    url.hostname === "localhost" ||
    url.hostname === "[::1]" ||
    /^127\.(\d+\.){2}\d+$/.test(url.hostname);
  if (
    url.protocol !== "https:" &&
    (url.protocol !== "http:" ||
      (!loopback && !(form.plain && form.provider.id === "openai-compatible")))
  )
    return "Use HTTPS or loopback HTTP. Custom providers can explicitly allow plain HTTP.";
}

export function orderedAccounts(accounts: readonly ProviderAccount[]) {
  return [...accounts].sort(
    (a, b) => b.priority - a.priority || a.alias.localeCompare(b.alias),
  );
}
export function modelPrice(price: number | null, source: string | null) {
  return price !== null && source === "provider"
    ? `$${price.toLocaleString("en-US", { maximumFractionDigits: 6 })}/M tokens (provider-reported)`
    : unavailable;
}
