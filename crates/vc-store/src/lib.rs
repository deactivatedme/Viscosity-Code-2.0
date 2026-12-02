#![forbid(unsafe_code)]
mod accounts;
mod agents;
mod arena;
mod audit;
pub use audit::AuditRecord;
mod backgrounds;
mod checkpoints;
mod devin;
pub use devin::now;
mod handoffs;
mod health;
mod memory;
mod missions;
mod overview;
mod retention;
pub use overview::OverviewQuery;
pub use retention::{KEPT_KINDS, RetentionPolicy, StoredEvent};
mod servers;
mod timeline;
mod usage;
pub use usage::AdapterFacts;

use chrono::{SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, time::Duration};
use uuid::Uuid;
use vc_protocol::{PutRecoveryParams, RecoveryBuffer, RecoveryEntry, Workspace};

const MIGRATIONS: &[(i64, &str, &str)] = &[
    (
        1,
        "0001_init.sql",
        include_str!("../migrations/0001_init.sql"),
    ),
    (
        2,
        "0002_backgrounds.sql",
        include_str!("../migrations/0002_backgrounds.sql"),
    ),
    (
        3,
        "0003_agents.sql",
        include_str!("../migrations/0003_agents.sql"),
    ),
    (
        4,
        "0004_missions.sql",
        include_str!("../migrations/0004_missions.sql"),
    ),
    (
        5,
        "0005_accounts.sql",
        include_str!("../migrations/0005_accounts.sql"),
    ),
    (
        6,
        "0006_usage.sql",
        include_str!("../migrations/0006_usage.sql"),
    ),
    (
        7,
        "0007_servers.sql",
        include_str!("../migrations/0007_servers.sql"),
    ),
    (
        8,
        "0008_checkpoints.sql",
        include_str!("../migrations/0008_checkpoints.sql"),
    ),
    (
        9,
        "0009_arena.sql",
        include_str!("../migrations/0009_arena.sql"),
    ),
    (
        10,
        "0010_health.sql",
        include_str!("../migrations/0010_health.sql"),
    ),
    (
        11,
        "0011_memory.sql",
        include_str!("../migrations/0011_memory.sql"),
    ),
    (
        12,
        "0012_usage_share.sql",
        include_str!("../migrations/0012_usage_share.sql"),
    ),
    (
        13,
        "0013_server_helper_mode.sql",
        include_str!("../migrations/0013_server_helper_mode.sql"),
    ),
    (
        14,
        "0014_server_projects.sql",
        include_str!("../migrations/0014_server_projects.sql"),
    ),
    (
        15,
        "0015_agent_session_facts.sql",
        include_str!("../migrations/0015_agent_session_facts.sql"),
    ),
    (
        16,
        "0016_devin.sql",
        include_str!("../migrations/0016_devin.sql"),
    ),
    (
        17,
        "0017_usage_provenance.sql",
        include_str!("../migrations/0017_usage_provenance.sql"),
    ),
    (
        18,
        "0018_handoffs.sql",
        include_str!("../migrations/0018_handoffs.sql"),
    ),
    (
        19,
        "0019_mission_task_spec.sql",
        include_str!("../migrations/0019_mission_task_spec.sql"),
    ),
    (
        20,
        "0020_agent_overview.sql",
        include_str!("../migrations/0020_agent_overview.sql"),
    ),
    (
        21,
        "0021_audit_log.sql",
        include_str!("../migrations/0021_audit_log.sql"),
    ),
    (
        22,
        "0022_dark_default.sql",
        include_str!("../migrations/0022_dark_default.sql"),
    ),
    (
        23,
        "0023_event_archive.sql",
        include_str!("../migrations/0023_event_archive.sql"),
    ),
];

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database schema version {found} exceeds supported version {supported}")]
    NewerSchema { found: i64, supported: i64 },
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// A query parameter the store cannot use, e.g. a time bound that is not RFC 3339.
    #[error("{0}")]
    InvalidQuery(String),
}
type Result<T> = std::result::Result<T, StoreError>;

pub struct Store {
    connection: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        check_version(&connection)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        for &(version, name, sql) in MIGRATIONS {
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let current = check_version(&tx)?;
            if current < version {
                tx.execute_batch(
                    "CREATE TABLE IF NOT EXISTS schema_migrations (
                        version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL
                    );",
                )?;
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations VALUES (?1, ?2, ?3)",
                    params![version, name, timestamp()],
                )?;
            }
            tx.commit()?;
        }
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Ok(Self { connection })
    }

    pub fn get_all(&self, scope: &str) -> Result<BTreeMap<String, Value>> {
        let mut stmt = self
            .connection
            .prepare("SELECT key, value_json FROM settings WHERE scope = ?1")?;
        let rows = stmt.query_map([scope], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (key, json) = row?;
            Ok((key, serde_json::from_str(&json)?))
        })
        .collect()
    }

    pub fn set(&self, scope: &str, key: &str, json: &Value) -> Result<()> {
        self.connection.execute(
            "INSERT INTO settings VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(scope, key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![scope, key, serde_json::to_string(json)?, timestamp()],
        )?;
        Ok(())
    }

    pub fn remove(&self, scope: &str, key: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM settings WHERE scope = ?1 AND key = ?2",
            params![scope, key],
        )?;
        Ok(())
    }

    pub fn workspace_id_at_root(&self, root: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id FROM workspaces WHERE root_path=?1",
                [root],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn upsert_by_root(&self, root_path: &Path) -> Result<Workspace> {
        let root_path = &vc_platform::native_path(root_path);
        #[cfg(windows)]
        if matches!(root_path.components().next(), Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
        {
            let normalized = root_path.to_string_lossy();
            let legacy = format!(r"\\?\{normalized}");
            self.connection.execute(
                "UPDATE workspaces SET root_path=?2 WHERE root_path=?1
                 AND NOT EXISTS (SELECT 1 FROM workspaces WHERE root_path=?2)",
                params![legacy, normalized],
            )?;
        }
        let name = root_path
            .file_name()
            .unwrap_or(root_path.as_os_str())
            .to_string_lossy();
        let raw = self.connection.query_row(
            "INSERT INTO workspaces (id, root_path, name, last_opened_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(root_path) DO UPDATE SET last_opened_at = excluded.last_opened_at
             RETURNING id, root_path, name, last_opened_at, state_json",
            params![
                Uuid::new_v4().to_string(),
                root_path.to_string_lossy(),
                name,
                timestamp()
            ],
            workspace_row,
        )?;
        workspace_from_row(raw)
    }

    pub fn recent(&self, limit: u32) -> Result<Vec<Workspace>> {
        let mut stmt = self.connection.prepare(
            "SELECT id, root_path, name, last_opened_at, state_json FROM workspaces
             ORDER BY last_opened_at DESC, id LIMIT ?1",
        )?;
        stmt.query_map([limit], workspace_row)?
            .map(|row| workspace_from_row(row?))
            .collect()
    }

    pub fn save_state(&self, id: &str, json: &Value) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE workspaces SET state_json = ?2 WHERE id = ?1",
            params![id, serde_json::to_string(json)?],
        )? != 0)
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        self.connection
            .execute("DELETE FROM workspaces WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn forget_all(&self) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute("DELETE FROM settings WHERE scope IN (SELECT 'workspace:' || id FROM workspaces) OR (scope='user' AND key='lastWorkspaceId')", [])?;
        transaction.execute("DELETE FROM workspaces", [])?;
        transaction.commit()?;
        Ok(())
    }

    pub fn recovery_put(&self, entry: &PutRecoveryParams) -> Result<()> {
        self.connection.execute(
            "INSERT INTO recovery_buffers VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(workspace_id, path) DO UPDATE SET content = excluded.content,
             base_hash = excluded.base_hash, updated_at = excluded.updated_at",
            params![
                entry.workspace_id,
                entry.path,
                entry.content,
                entry.base_hash,
                timestamp()
            ],
        )?;
        Ok(())
    }

    pub fn recovery_get(&self, id: &str, path: &str) -> Result<Option<RecoveryBuffer>> {
        Ok(self.connection.query_row(
            "SELECT path, content, base_hash, updated_at FROM recovery_buffers WHERE workspace_id = ?1 AND path = ?2",
            params![id, path],
            |row| Ok(RecoveryBuffer { path: row.get(0)?, content: row.get(1)?, base_hash: row.get(2)?, updated_at: row.get(3)? }),
        ).optional()?)
    }

    pub fn recovery_list(&self, id: &str) -> Result<Vec<RecoveryEntry>> {
        let mut stmt = self.connection.prepare(
            "SELECT path, base_hash, updated_at FROM recovery_buffers WHERE workspace_id = ?1 ORDER BY path",
        )?;
        Ok(stmt
            .query_map([id], |row| {
                Ok(RecoveryEntry {
                    path: row.get(0)?,
                    base_hash: row.get(1)?,
                    updated_at: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn recovery_delete(&self, id: &str, path: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM recovery_buffers WHERE workspace_id = ?1 AND path = ?2",
            params![id, path],
        )?;
        Ok(())
    }
}

fn check_version(connection: &Connection) -> Result<i64> {
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'schema_migrations')",
        [], |row| row.get(0),
    )?;
    let current = if exists {
        connection.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        0
    };
    let supported = MIGRATIONS.last().map_or(0, |migration| migration.0);
    if current > supported {
        return Err(StoreError::NewerSchema {
            found: current,
            supported,
        });
    }
    Ok(current)
}

/// A bounded summary of an agent's tool request for the audit record: strings are cut at 2 KiB
/// and at most 32 fields or items per level are kept (redaction happens on append).
fn request_summary(value: &Value) -> Value {
    fn cut(value: &Value, depth: usize) -> Value {
        match value {
            Value::String(text) if text.len() > 2048 => {
                Value::String(format!("{}…", &text[..text.floor_char_boundary(2048)]))
            }
            Value::Array(items) if depth < 4 => Value::Array(
                items
                    .iter()
                    .take(32)
                    .map(|item| cut(item, depth + 1))
                    .collect(),
            ),
            Value::Object(entries) if depth < 4 => Value::Object(
                entries
                    .iter()
                    .take(32)
                    .map(|(key, item)| (key.clone(), cut(item, depth + 1)))
                    .collect(),
            ),
            Value::Array(_) | Value::Object(_) => Value::String("…".into()),
            other => other.clone(),
        }
    }
    cut(value, 0)
}

fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

type WorkspaceRow = (String, String, String, String, String);
fn workspace_row(row: &Row<'_>) -> rusqlite::Result<WorkspaceRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}
fn workspace_from_row(
    (id, root_path, name, last_opened_at, json): WorkspaceRow,
) -> Result<Workspace> {
    Ok(Workspace {
        id,
        root_path: vc_platform::native_path(Path::new(&root_path))
            .to_string_lossy()
            .into_owned(),
        name,
        last_opened_at,
        state: serde_json::from_str(&json)?,
        missing: None,
    })
}

#[cfg(test)]
mod tests;
