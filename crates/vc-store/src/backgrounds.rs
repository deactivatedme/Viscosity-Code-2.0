use super::{Result, Store, timestamp};
use rusqlite::{OptionalExtension, Row, params};
use vc_protocol::BackgroundItem;

impl Store {
    pub fn backgrounds(&self) -> Result<Vec<BackgroundItem>> {
        let mut statement = self.connection.prepare(
            "SELECT id, name, mime, size, created_at FROM backgrounds ORDER BY created_at DESC, id",
        )?;
        Ok(statement
            .query_map([], background_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn background(&self, id: &str) -> Result<Option<BackgroundItem>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id, name, mime, size, created_at FROM backgrounds WHERE id = ?1",
                [id],
                background_row,
            )
            .optional()?)
    }

    pub fn add_background(
        &self,
        id: String,
        name: String,
        mime: String,
        size: u64,
    ) -> Result<Option<BackgroundItem>> {
        let db_size = i64::try_from(size)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let created_at = timestamp();
        let inserted = self.connection.execute(
            "INSERT INTO backgrounds (id, name, mime, size, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5 WHERE (SELECT COUNT(*) FROM backgrounds) < 100",
            params![id, name, mime, db_size, created_at],
        )?;
        Ok((inserted == 1).then_some(BackgroundItem {
            id,
            name,
            mime,
            size,
            created_at,
        }))
    }

    pub fn remove_background(&self, id: &str) -> Result<bool> {
        Ok(self
            .connection
            .execute("DELETE FROM backgrounds WHERE id = ?1", [id])?
            == 1)
    }
}

fn background_row(row: &Row<'_>) -> rusqlite::Result<BackgroundItem> {
    Ok(BackgroundItem {
        id: row.get(0)?,
        name: row.get(1)?,
        mime: row.get(2)?,
        size: u64::try_from(row.get::<_, i64>(3)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        created_at: row.get(4)?,
    })
}
