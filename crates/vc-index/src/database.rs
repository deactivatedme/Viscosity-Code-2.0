use super::{Progress, err, parse, resolve};
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};
use vc_fs::PathPolicy;
use vc_protocol::*;

const SCHEMA_VERSION: u32 = 1;
const MAX_BYTES: u64 = 1024 * 1024;

pub(crate) fn reader(path: &Path) -> Result<Connection, RpcError> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?;
    conn.busy_timeout(std::time::Duration::from_secs(2))
        .map_err(err)?;
    Ok(conn)
}

fn open(path: &Path) -> Result<Connection, RpcError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut conn = Connection::open(path).map_err(err)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
        .map_err(err)?;
    let version = conn
        .query_row("SELECT schema_version FROM index_meta", [], |row| {
            row.get::<_, u32>(0)
        })
        .ok();
    if version != Some(SCHEMA_VERSION) {
        let tx = conn.transaction().map_err(err)?;
        tx.execute_batch("DROP TABLE IF EXISTS imports; DROP TABLE IF EXISTS symbols; DROP TABLE IF EXISTS files; DROP TABLE IF EXISTS skipped; DROP TABLE IF EXISTS index_meta;").map_err(err)?;
        tx.execute_batch(include_str!("schema.sql")).map_err(err)?;
        tx.commit().map_err(err)?;
    }
    Ok(conn)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    mtime: i64,
}
struct Snapshot {
    stamp: Stamp,
    hash: String,
    lang: &'static str,
    symbols: Vec<IndexSymbol>,
    imports: Vec<parse::Import>,
}

enum Scanned {
    Changed(Snapshot),
    Same(Stamp),
    Skipped(&'static str, Stamp),
    Removed,
}

fn inspect(
    policy: &PathPolicy,
    path: &Path,
    relative: &str,
    stamp: Stamp,
    hash: Option<&str>,
) -> Result<Scanned, RpcError> {
    if stamp.size > MAX_BYTES {
        return Ok(Scanned::Skipped("large", stamp));
    }
    let file = match policy.read_file(path, Some(MAX_BYTES), None) {
        Ok(file) => file,
        Err(error) => {
            return match error.code {
                ErrorCode::BinaryFile => Ok(Scanned::Skipped("binary", stamp)),
                ErrorCode::TooLarge => Ok(Scanned::Skipped("large", stamp)),
                ErrorCode::NotFound | ErrorCode::PathOutsideWorkspace => Ok(Scanned::Removed),
                _ => Err(error),
            };
        }
    };
    if Some(file.hash.as_str()) == hash {
        return Ok(Scanned::Same(stamp));
    }
    let (symbols, imports) = parse::parse(relative, &file.content);
    Ok(Scanned::Changed(Snapshot {
        stamp,
        hash: file.hash,
        lang: parse::language(relative).0,
        symbols,
        imports,
    }))
}

pub(crate) fn refresh(
    root: &Path,
    db: &Path,
    exclude: &[String],
    force: bool,
    changes: Option<&BTreeSet<String>>,
    progress: &Progress<'_>,
) -> Result<(), RpcError> {
    use vc_search::walk::{globs, relative, state, walk_with_threads};
    let mut conn = open(db)?;
    let policy = {
        let mut value = PathPolicy::default();
        value.add_root(root)?;
        value
    };
    let known = {
        let mut statement = conn.prepare("SELECT path,size,mtime_ms,hash FROM files UNION ALL SELECT path,size,mtime_ms,NULL FROM skipped").map_err(err)?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        Stamp {
                            size: row.get::<_, i64>(1)? as u64,
                            mtime: row.get(2)?,
                        },
                        row.get::<_, Option<String>>(3)?,
                    ),
                ))
            })
            .map_err(err)?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()
            .map_err(err)?
    };
    let affected = |path: &str| {
        changes.is_none_or(|updates| {
            updates.contains(path)
                || path
                    .match_indices('/')
                    .any(|(depth, _)| updates.contains(&path[..depth]))
        })
    };
    let excluded = globs(exclude)?;
    let candidates = Mutex::new(BTreeMap::new());
    progress("scanning", 0, 0);
    // Traverse with the same filters as search. An event update stats/parses only event paths.
    walk_with_threads(root, true, 1, |path| {
        if let Some(relative) = relative(root, path)
            && !excluded.is_match(&relative)
            && !relative.split('/').any(|segment| segment == ".git")
            && affected(&relative)
            && let Ok(meta) = path.metadata()
        {
            let stamp = Stamp {
                size: meta.len(),
                mtime: meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |time| time.as_millis() as i64),
            };
            state(&candidates).insert(relative, stamp);
        }
        ignore::WalkState::Continue
    });
    let candidates = candidates
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    let removed: Vec<_> = known
        .keys()
        .filter(|path| affected(path) && !candidates.contains_key(*path))
        .collect();
    let queued: Vec<_> = candidates
        .iter()
        .filter(|(path, stamp)| {
            force || changes.is_some() || known.get(*path).is_none_or(|(old, _)| old != *stamp)
        })
        .collect();
    let total = queued.len() as u32;
    let done = AtomicU32::new(0);
    progress("indexing", 0, total);
    let scanned: Vec<_> = queued
        .par_iter()
        .map(|(path, stamp)| {
            let hash = (!force)
                .then(|| known.get(*path).and_then(|(_, hash)| hash.as_deref()))
                .flatten();
            let result = inspect(&policy, &root.join(path), path, **stamp, hash);
            let count = done.fetch_add(1, Ordering::Relaxed) + 1;
            if count.is_multiple_of(32) || count == total {
                progress("indexing", count, total);
            }
            (*path, result)
        })
        .collect();
    let tx = conn.transaction().map_err(err)?;
    for path in removed {
        erase(&tx, path)?;
    }
    let now = chrono::Utc::now().to_rfc3339();
    for (path, scan) in scanned {
        match scan {
            Ok(Scanned::Changed(file)) => write(&tx, path, file, &now)?,
            Ok(Scanned::Same(stamp)) => {
                tx.execute(
                    "UPDATE files SET size=?2, mtime_ms=?3 WHERE path=?1",
                    params![path, stamp.size as i64, stamp.mtime],
                )
                .map_err(err)?;
            }
            Ok(Scanned::Skipped(reason, stamp)) => {
                erase(&tx, path)?;
                tx.execute(
                    "INSERT INTO skipped VALUES(?1, ?2, ?3, ?4)",
                    params![path, stamp.size as i64, stamp.mtime, reason],
                )
                .map_err(err)?;
            }
            Ok(Scanned::Removed) => erase(&tx, path)?,
            Err(error) => tracing::debug!(%error, "Skipping unreadable index file"),
        }
    }
    progress("resolving", total, total);
    resolve_imports(&tx)?;
    tx.execute("UPDATE index_meta SET last_indexed_at=?1", [&now])
        .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(())
}

fn erase(conn: &Connection, path: &str) -> Result<(), RpcError> {
    conn.execute("DELETE FROM files WHERE path=?1", [path])
        .map_err(err)?;
    conn.execute("DELETE FROM skipped WHERE path=?1", [path])
        .map_err(err)?;
    Ok(())
}

fn write(conn: &Connection, path: &str, file: Snapshot, now: &str) -> Result<(), RpcError> {
    conn.execute("DELETE FROM skipped WHERE path=?1", [path])
        .map_err(err)?;
    let id: i64 = conn.query_row("INSERT INTO files(path,lang,size,hash,mtime_ms,indexed_at) VALUES(?1,?2,?3,?4,?5,?6)
        ON CONFLICT(path) DO UPDATE SET lang=excluded.lang,size=excluded.size,hash=excluded.hash,mtime_ms=excluded.mtime_ms,indexed_at=excluded.indexed_at RETURNING id",
        params![path, file.lang, file.stamp.size as i64, file.hash, file.stamp.mtime, now], |row| row.get(0)).map_err(err)?;
    conn.execute("DELETE FROM symbols WHERE file_id=?1", [id])
        .map_err(err)?;
    conn.execute("DELETE FROM imports WHERE file_id=?1", [id])
        .map_err(err)?;
    let mut symbols = conn.prepare_cached("INSERT INTO symbols(file_id,name,kind,container,start_line,start_col,end_line,end_col,signature) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)").map_err(err)?;
    for item in file.symbols {
        symbols
            .execute(params![
                id,
                item.name,
                item.kind,
                item.container,
                item.start_line,
                item.start_col,
                item.end_line,
                item.end_col,
                item.signature
            ])
            .map_err(err)?;
    }
    let mut imports = conn
        .prepare_cached(
            "INSERT OR IGNORE INTO imports(file_id,raw,line,module,target) VALUES(?1,?2,?3,?4,?5)",
        )
        .map_err(err)?;
    for item in file.imports {
        imports
            .execute(params![id, item.raw, item.line, item.module, item.target])
            .map_err(err)?;
    }
    Ok(())
}

fn resolve_imports(conn: &Connection) -> Result<(), RpcError> {
    let ids = conn
        .prepare("SELECT path,id FROM files")
        .map_err(err)?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        .map_err(err)?;
    let names = ids.keys().cloned().collect();
    let mut imports = conn.prepare("SELECT i.rowid,f.path,f.lang,i.module,i.target,i.resolved_file_id FROM imports i JOIN files f ON f.id=i.file_id").map_err(err)?;
    let pending = imports
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    let mut update = conn
        .prepare_cached("UPDATE imports SET resolved_file_id=?2 WHERE rowid=?1")
        .map_err(err)?;
    for (row, path, lang, module, target, previous) in pending {
        let answer = resolve::resolve(&path, &lang, &module, &target, &names)
            .and_then(|value| ids.get(&value).copied());
        if answer != previous {
            update.execute(params![row, answer]).map_err(err)?;
        }
    }
    Ok(())
}

pub(crate) fn status(conn: &Connection, state: String) -> Result<IndexStatus, RpcError> {
    let count = |query: &str| conn.query_row(query, [], |row| row.get(0)).map_err(err);
    let mut query = conn
        .prepare("SELECT lang,count(*) FROM files GROUP BY lang ORDER BY lang")
        .map_err(err)?;
    let languages = query
        .query_map([], |row| {
            Ok(IndexLanguage {
                lang: row.get(0)?,
                files: row.get(1)?,
            })
        })
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    Ok(IndexStatus {
        state,
        files: count("SELECT count(*) FROM files")?,
        symbols: count("SELECT count(*) FROM symbols")?,
        imports: count("SELECT count(*) FROM imports")?,
        resolved_imports: count("SELECT count(*) FROM imports WHERE resolved_file_id IS NOT NULL")?,
        skipped: IndexSkipped {
            too_large: count("SELECT count(*) FROM skipped WHERE reason='large'")?,
            binary: count("SELECT count(*) FROM skipped WHERE reason='binary'")?,
        },
        last_indexed_at: conn
            .query_row("SELECT last_indexed_at FROM index_meta", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(err)?
            .flatten(),
        languages,
    })
}
