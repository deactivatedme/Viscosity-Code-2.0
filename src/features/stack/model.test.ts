import { expect, it } from "vitest";
import type { ProviderDescriptor } from "../../protocol/generated/ProviderDescriptor";
import type { ProviderAccount } from "../../protocol/generated/ProviderAccount";
import { checkForm, modelPrice, orderedAccounts } from "./model";

const custom: ProviderDescriptor = {
  id: "openai-compatible",
  name: "Custom",
  authMethods: ["api_key", "env_var", "none"],
  defaultBaseUrl: null,
  metered: true,
  notes: "",
};

it("validates loopback/HTTPS, key presence, and environment variable names", () => {
  const form = {
    provider: custom,
    alias: "demo",
    auth: "env_var" as const,
    secret: "",
    env: "KEY_FIXTURE",
    base: "http://127.0.0.2/v1",
    plain: false,
    editing: false,
  };
  expect(checkForm(form)).toBeUndefined();
  expect(checkForm({ ...form, env: "2_BAD" })).toContain("variable name");
  expect(checkForm({ ...form, base: "http://example.test/v1" })).toContain(
    "HTTPS",
  );
  expect(
    checkForm({ ...form, base: "http://example.test/v1", plain: true }),
  ).toBeUndefined();
  expect(checkForm({ ...form, auth: "api_key" })).toContain("API key");
  expect(
    checkForm({ ...form, auth: "api_key", editing: true }),
  ).toBeUndefined();
  expect(
    checkForm({ ...form, base: "https://username:hidden@example.test/" }),
  ).toContain("credentials");
});
it("orders priorities and never labels missing metrics as zero", () => {
  const account = (alias: string, priority: number) =>
    ({ alias, priority }) as ProviderAccount;
  expect(
    orderedAccounts([account("C", 0), account("B", 1), account("A", 1)]).map(
      ({ alias }) => alias,
    ),
  ).toEqual(["A", "B", "C"]);
  expect(modelPrice(0, "provider")).toContain("provider-reported");
  expect(modelPrice(null, "provider")).toBe("Unavailable");
  expect(modelPrice(1, null)).toBe("Unavailable");
});
