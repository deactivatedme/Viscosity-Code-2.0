use crate::{Result, Store};
use rusqlite::{Row, params, types::Type};
use vc_protocol::{EnvironmentTaskKind, HealthResult};

fn parse<T: serde::de::DeserializeOwned>(value: &str, column: usize) -> rusqlite::Result<T> {
    serde_json::from_str(value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
    })
}

fn row(value: &Row<'_>) -> rusqlite::Result<HealthResult> {
    Ok(HealthResult {
        id: value.get(0)?,
        workspace_id: value.get(1)?,
        task_id: value.get(2)?,
        label: value.get(3)?,
        kind: match value.get::<_, Option<String>>(4)?.as_deref() {
            Some("build") => Some(EnvironmentTaskKind::Build),
            Some("test") => Some(EnvironmentTaskKind::Test),
            Some("lint") => Some(EnvironmentTaskKind::Lint),
            Some("other") => Some(EnvironmentTaskKind::Other),
            _ => None,
        },
        argv: parse(&value.get::<_, String>(5)?, 5)?,
        exit_code: value.get(6)?,
        duration_ms: value.get::<_, i64>(7)?.max(0) as u64,
        output_tail: value.get(8)?,
        started_at: value.get(9)?,
        trigger: value.get(10)?,
    })
}

impl Store {
    pub fn health_append(&self, mut value: HealthResult) -> Result<HealthResult> {
        let kind = value.kind.map(|kind| match kind {
            EnvironmentTaskKind::Build => "build",
            EnvironmentTaskKind::Test => "test",
            EnvironmentTaskKind::Lint => "lint",
            EnvironmentTaskKind::Other => "other",
        });
        self.connection.execute(
            "INSERT INTO health_runs (workspace_id, task_id, label, kind, argv_json, exit_code, duration_ms, output_tail, started_at, trigger) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![value.workspace_id, value.task_id, value.label, kind,
                serde_json::to_string(&value.argv)?, value.exit_code, i64::try_from(value.duration_ms).unwrap_or(i64::MAX),
                value.output_tail, value.started_at, value.trigger]
        )?;
        value.id = self.connection.last_insert_rowid();
        Ok(value)
    }

    pub fn health_history(&self, workspace: &str, limit: u32) -> Result<Vec<HealthResult>> {
        let mut statement = self.connection.prepare(
            "SELECT * FROM health_runs WHERE workspace_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        Ok(statement
            .query_map(params![workspace, limit], row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn health_latest(&self, workspace: &str) -> Result<Vec<HealthResult>> {
        let mut statement = self.connection.prepare(
            "SELECT * FROM health_runs WHERE id IN (
                SELECT MAX(id) FROM health_runs WHERE workspace_id = ?1 GROUP BY task_id
             ) ORDER BY id DESC",
        )?;
        Ok(statement
            .query_map([workspace], row)?
            .collect::<rusqlite::Result<_>>()?)
    }
}
