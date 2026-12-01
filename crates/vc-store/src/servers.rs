use super::{Result, Store, timestamp};
use rusqlite::{OptionalExtension, Row, params};
use vc_protocol::{HelperMode, ServerLog, ServerOptions, ServerProfile, ServerProject, SshAuth};

const FIELDS: &str = "id,name,host,port,username,auth_method,key_path,jump_server_id,default_dir,connect_timeout_secs,keepalive_secs,auto_reconnect,created_at,updated_at,helper_mode";

fn read(row: &Row<'_>) -> rusqlite::Result<ServerProfile> {
    let auth: String = row.get(5)?;
    let mode: String = row.get(14)?;
    Ok(ServerProfile {
        id: row.get(0)?,
        options: ServerOptions {
            name: row.get(1)?,
            host: row.get(2)?,
            port: row.get(3)?,
            username: row.get(4)?,
            auth_method: match auth.as_str() {
                "key" => SshAuth::Key,
                "agent" => SshAuth::Agent,
                _ => SshAuth::Password,
            },
            key_path: row.get(6)?,
            jump_server_id: row.get(7)?,
            default_dir: row.get(8)?,
            connect_timeout_secs: row.get(9)?,
            keepalive_secs: row.get(10)?,
            auto_reconnect: row.get(11)?,
            helper_mode: Some(match mode.as_str() {
                "persistent" => HelperMode::Persistent,
                _ => HelperMode::Session,
            }),
        },
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

impl Store {
    pub fn servers(&self) -> Result<Vec<ServerProfile>> {
        let mut statement = self
            .connection
            .prepare(&format!("SELECT {FIELDS} FROM servers ORDER BY name"))?;
        Ok(statement
            .query_map([], read)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn server(&self, id: &str) -> Result<Option<ServerProfile>> {
        Ok(self
            .connection
            .query_row(
                &format!("SELECT {FIELDS} FROM servers WHERE id=?1"),
                [id],
                read,
            )
            .optional()?)
    }

    pub fn server_save(&self, id: &str, options: ServerOptions) -> Result<ServerProfile> {
        let auth = match options.auth_method {
            SshAuth::Key => "key",
            SshAuth::Agent => "agent",
            SshAuth::Password => "password",
        };
        // The host resolves an absent mode before saving; the schema default covers the rest.
        let mode = match options.helper_mode {
            Some(HelperMode::Persistent) => "persistent",
            Some(HelperMode::Session) | None => "session",
        };
        Ok(self.connection.query_row(&format!(
            "INSERT INTO servers ({FIELDS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?13,?14)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, host=excluded.host, port=excluded.port,
             username=excluded.username, auth_method=excluded.auth_method, key_path=excluded.key_path,
             jump_server_id=excluded.jump_server_id, default_dir=excluded.default_dir,
             connect_timeout_secs=excluded.connect_timeout_secs, keepalive_secs=excluded.keepalive_secs,
             auto_reconnect=excluded.auto_reconnect, helper_mode=excluded.helper_mode,
             updated_at=excluded.updated_at RETURNING {FIELDS}"),
            params![id,options.name,options.host,options.port,options.username,auth,options.key_path,
                options.jump_server_id,options.default_dir,options.connect_timeout_secs,options.keepalive_secs,
                options.auto_reconnect,timestamp(),mode], read)?)
    }

    pub fn server_delete(&self, id: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("DELETE FROM connection_log WHERE server_id=?1", [id])?;
        tx.execute("DELETE FROM servers WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// The project directories of a server, most recently opened first.
    pub fn server_projects(&self, id: &str) -> Result<Vec<ServerProject>> {
        let mut stmt = self.connection.prepare(
            "SELECT path,last_opened_at FROM server_projects WHERE server_id=?1
             ORDER BY last_opened_at DESC, path",
        )?;
        Ok(stmt
            .query_map([id], |row| {
                Ok(ServerProject {
                    path: row.get(0)?,
                    last_opened_at: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Records that a project directory was opened or added now. Each server keeps its 50
    /// most recent ones.
    pub fn server_project_save(&self, id: &str, path: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO server_projects(server_id,path,last_opened_at)
             SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM servers WHERE id=?1)
             ON CONFLICT(server_id,path) DO UPDATE SET last_opened_at=excluded.last_opened_at",
            params![id, path, timestamp()],
        )?;
        tx.execute(
            "DELETE FROM server_projects WHERE server_id=?1 AND path NOT IN
             (SELECT path FROM server_projects WHERE server_id=?1
              ORDER BY last_opened_at DESC, path LIMIT 50)",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn server_project_remove(&self, id: &str, path: &str) -> Result<()> {
        self.connection.execute(
            "DELETE FROM server_projects WHERE server_id=?1 AND path=?2",
            params![id, path],
        )?;
        Ok(())
    }

    pub fn server_log(&self, id: &str) -> Result<Vec<ServerLog>> {
        let mut stmt = self.connection.prepare("SELECT ts,level,message FROM connection_log WHERE server_id=?1 ORDER BY id DESC LIMIT 500")?;
        Ok(stmt
            .query_map([id], |row| {
                Ok(ServerLog {
                    ts: row.get(0)?,
                    level: row.get(1)?,
                    message: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn server_record(&self, id: &str, level: &str, message: &str) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute("INSERT INTO connection_log(server_id,ts,level,message) SELECT ?1,?2,?3,?4 WHERE EXISTS(SELECT 1 FROM servers WHERE id=?1)", params![id,timestamp(),level,message])?;
        tx.execute(
            "DELETE FROM connection_log WHERE server_id=?1 AND id NOT IN
            (SELECT id FROM connection_log WHERE server_id=?1 ORDER BY id DESC LIMIT 500)",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }
}
