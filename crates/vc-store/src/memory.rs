use crate::{Result, Store};
use rusqlite::{Connection, Row, params};
use vc_protocol::{MemoryInput, MemoryItem};

fn read_enum<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let value: String = row.get(index)?;
    serde_json::from_value(serde_json::Value::String(value)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn item(row: &Row<'_>) -> rusqlite::Result<MemoryItem> {
    Ok(MemoryItem {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        category: read_enum(row, 2)?,
        title: row.get(3)?,
        body: row.get(4)?,
        source: read_enum(row, 5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
        enabled: row.get(8)?,
    })
}

fn save(conn: &Connection, input: MemoryInput) -> Result<MemoryItem> {
    let category = serde_json::to_value(input.category)?;
    let source = serde_json::to_value(input.source)?;
    let timestamp = chrono::Utc::now().to_rfc3339();
    let data = params![
        input
            .id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        input.workspace_id,
        category.as_str(),
        input.title.trim(),
        input.body,
        source.as_str(),
        timestamp,
        input.enabled
    ];
    let sql = if input.id.is_some() {
        "UPDATE project_memory SET category=?3,title=?4,body=?5,source=?6,updated_at=?7,enabled=?8 WHERE id=?1 AND workspace_id=?2 RETURNING *"
    } else {
        "INSERT INTO project_memory VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8) RETURNING *"
    };
    Ok(conn.query_row(sql, data, item)?)
}

impl Store {
    pub fn memory_list(&self, workspace: &str) -> Result<Vec<MemoryItem>> {
        let mut statement = self.connection.prepare(
            "SELECT * FROM project_memory WHERE workspace_id=?1 ORDER BY category,created_at,id",
        )?;
        Ok(statement
            .query_map([workspace], item)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn memory_save(&self, input: MemoryInput) -> Result<MemoryItem> {
        save(&self.connection, input)
    }

    pub fn memory_delete(&self, workspace: &str, id: &str) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM project_memory WHERE workspace_id=?1 AND id=?2",
            params![workspace, id],
        )? > 0)
    }

    pub fn memory_clear(&self, workspace: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM project_memory WHERE workspace_id=?1",
            [workspace],
        )?;
        Ok(())
    }

    pub fn memory_import(&mut self, inputs: Vec<MemoryInput>) -> Result<Vec<MemoryItem>> {
        let tx = self.connection.transaction()?;
        let items = inputs
            .into_iter()
            .map(|input| save(&tx, input))
            .collect::<Result<Vec<_>>>()?;
        tx.commit()?;
        Ok(items)
    }
}
