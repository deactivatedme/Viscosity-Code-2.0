CREATE TABLE provider_accounts (
  id TEXT PRIMARY KEY, provider TEXT NOT NULL, alias TEXT NOT NULL UNIQUE,
  auth_method TEXT NOT NULL, env_var TEXT, base_url TEXT,
  metered INTEGER NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
  priority INTEGER NOT NULL DEFAULT 0, status_json TEXT, created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL, allow_plain_http INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE provider_models (
  account_id TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
  model_id TEXT NOT NULL, display_name TEXT, context_window INTEGER,
  input_price_per_mtok REAL, output_price_per_mtok REAL, price_source TEXT,
  fetched_at TEXT NOT NULL, PRIMARY KEY (account_id, model_id)
);
CREATE TABLE metered_account_consent (
  account_id TEXT NOT NULL REFERENCES provider_accounts(id) ON DELETE CASCADE,
  workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  PRIMARY KEY (account_id, workspace_id)
);
