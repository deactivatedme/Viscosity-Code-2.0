use super::err;
use rusqlite::Connection;
use std::{collections::BTreeMap, path::Path};
use vc_protocol::*;

fn rows<T>(
    conn: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
    map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, RpcError> {
    conn.prepare(sql)
        .map_err(err)?
        .query_map(args, map)
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)
}

fn absolute(root: &Path, path: String) -> String {
    vc_platform::native_path(&root.join(path))
        .to_string_lossy()
        .into_owned()
}

fn symbol(row: &rusqlite::Row<'_>) -> rusqlite::Result<IndexSymbol> {
    Ok(IndexSymbol {
        path: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        container: row.get(3)?,
        start_line: row.get(4)?,
        start_col: row.get(5)?,
        end_line: row.get(6)?,
        end_col: row.get(7)?,
        signature: row.get(8)?,
    })
}

const SYMBOLS: &str = "SELECT f.path,s.name,s.kind,s.container,s.start_line,s.start_col,s.end_line,s.end_col,s.signature FROM symbols s JOIN files f ON f.id=s.file_id";

fn score(query: &str, name: &str) -> Option<u8> {
    let lower = name.to_lowercase();
    if lower == query {
        return Some(0);
    }
    if lower.starts_with(query) {
        return Some(1);
    }
    let mut new_word = true;
    let initials: String = name
        .chars()
        .filter(|letter| {
            let first = new_word || letter.is_uppercase();
            new_word = matches!(letter, '_' | '-' | ' ');
            first && !new_word
        })
        .collect::<String>()
        .to_lowercase();
    if initials.starts_with(query) || lower.contains(query) {
        return Some(2);
    }
    None
}

pub(crate) fn symbols(
    conn: &Connection,
    root: &Path,
    args: IndexSymbols,
) -> Result<Vec<IndexSymbol>, RpcError> {
    let query = args.query.trim().to_lowercase();
    let mut found: Vec<_> = rows(conn, SYMBOLS, [], symbol)?
        .into_iter()
        .filter(|symbol| {
            args.kinds
                .as_ref()
                .is_none_or(|kinds| kinds.contains(&symbol.kind))
        })
        .filter_map(|value| score(&query, &value.name).map(|rank| (rank, value)))
        .collect();
    found.sort_by(|(a, left), (b, right)| {
        (a, &left.path, left.start_line, left.start_col, &left.name).cmp(&(
            b,
            &right.path,
            right.start_line,
            right.start_col,
            &right.name,
        ))
    });
    Ok(found
        .into_iter()
        .take(args.limit.unwrap_or(100).min(1000) as usize)
        .map(|(_, mut value)| {
            value.path = absolute(root, value.path);
            value
        })
        .collect())
}

pub(crate) fn file_symbols(
    conn: &Connection,
    root: &Path,
    path: &str,
) -> Result<Vec<IndexSymbol>, RpcError> {
    rows(
        conn,
        &format!("{SYMBOLS} WHERE f.path=?1 ORDER BY s.start_line,s.start_col"),
        [path],
        |row| {
            let mut value = symbol(row)?;
            value.path = absolute(root, value.path);
            Ok(value)
        },
    )
}

pub(crate) fn dependencies(
    conn: &Connection,
    root: &Path,
    path: &str,
) -> Result<IndexDependencies, RpcError> {
    Ok(IndexDependencies {
        imports: rows(
            conn,
            "SELECT i.raw,t.path,i.line FROM imports i JOIN files f ON f.id=i.file_id LEFT JOIN files t ON t.id=i.resolved_file_id WHERE f.path=?1 ORDER BY i.line,i.raw",
            [path],
            |row| {
                Ok(IndexImport {
                    raw: row.get(0)?,
                    resolved_path: row
                        .get::<_, Option<String>>(1)?
                        .map(|name| absolute(root, name)),
                    line: row.get(2)?,
                })
            },
        )?,
        imported_by: rows(
            conn,
            "SELECT f.path,i.line FROM imports i JOIN files f ON f.id=i.file_id JOIN files t ON t.id=i.resolved_file_id WHERE t.path=?1 ORDER BY f.path,i.line",
            [path],
            |row| {
                Ok(IndexImportedBy {
                    path: absolute(root, row.get(0)?),
                    line: row.get(1)?,
                })
            },
        )?,
    })
}

struct Relationship {
    from: String,
    to: Option<String>,
    raw: String,
    line: u32,
    module: String,
}

fn relationships(conn: &Connection) -> Result<Vec<Relationship>, RpcError> {
    rows(
        conn,
        "SELECT f.path,t.path,i.raw,i.line,i.module FROM imports i JOIN files f ON f.id=i.file_id LEFT JOIN files t ON t.id=i.resolved_file_id ORDER BY f.path,i.line,i.raw",
        [],
        |row| {
            Ok(Relationship {
                from: row.get(0)?,
                to: row.get(1)?,
                raw: row.get(2)?,
                line: row.get(3)?,
                module: row.get(4)?,
            })
        },
    )
}

fn package(module: &str, raw: &str) -> String {
    if module.starts_with('.') {
        return module.into();
    }
    let mut parts = module.split(['/', '.', ':']);
    let first = parts.next().filter(|part| !part.is_empty()).unwrap_or(raw);
    if first.starts_with('@')
        && let Some(second) = parts.next()
    {
        return format!("{first}/{second}");
    }
    first.into()
}

pub(crate) fn graph(
    conn: &Connection,
    root: &Path,
    args: IndexGraphQuery,
) -> Result<IndexGraph, RpcError> {
    let dir = match args.scope {
        IndexGraphScope::Named(kind) if kind == "directories" => None,
        IndexGraphScope::Directory { directory } => {
            Some(directory.trim_end_matches('/').to_owned())
        }
        _ => return Err(RpcError::invalid_params("Unknown graph scope")),
    };
    let prefix = dir
        .as_ref()
        .filter(|dir| !dir.is_empty())
        .map(|dir| format!("{dir}/"))
        .unwrap_or_default();
    let classify = |path: &str| {
        let relative = path.strip_prefix(&prefix)?;
        match relative.split_once('/') {
            Some((name, _)) => Some((
                format!("directory:{prefix}{name}"),
                name.to_owned(),
                "directory",
            )),
            None if dir.is_some() => Some((format!("file:{path}"), relative.to_owned(), "file")),
            None => Some(("directory:".into(), ".".into(), "directory")),
        }
    };
    let mut nodes = BTreeMap::<String, IndexNode>::new();
    for (path, count) in rows(
        conn,
        "SELECT f.path,(SELECT count(*) FROM symbols s WHERE s.file_id=f.id) FROM files f ORDER BY f.path",
        [],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)),
    )? {
        if let Some((id, label, kind)) = classify(&path) {
            let node = nodes.entry(id.clone()).or_insert(IndexNode {
                id,
                label,
                kind: kind.into(),
                files: 0,
                symbols: 0,
            });
            node.files += 1;
            node.symbols += count;
        }
    }
    let limit = args.max_nodes.unwrap_or(200).clamp(1, 1000) as usize;
    let mut truncated = nodes.len() > limit;
    while nodes.len() > limit {
        nodes.pop_last();
    }
    let mut edges = BTreeMap::new();
    for relation in relationships(conn)? {
        let Some((from, _, _)) = classify(&relation.from) else {
            continue;
        };
        if !nodes.contains_key(&from) {
            continue;
        }
        let to = if let Some(path) = relation.to {
            let Some((target, _, _)) = classify(&path) else {
                continue;
            };
            target
        } else if args.include_external.unwrap_or(false) {
            let label = package(&relation.module, &relation.raw);
            let id = format!("external:{label}");
            if !nodes.contains_key(&id) {
                if nodes.len() == limit {
                    truncated = true;
                    continue;
                }
                nodes.insert(
                    id.clone(),
                    IndexNode {
                        id: id.clone(),
                        label,
                        kind: "external".into(),
                        files: 0,
                        symbols: 0,
                    },
                );
            }
            id
        } else {
            continue;
        };
        if from == to || !nodes.contains_key(&to) {
            continue;
        }
        let edge = edges
            .entry((from.clone(), to.clone()))
            .or_insert(IndexEdge {
                from,
                to,
                weight: 0,
                locations: Vec::new(),
            });
        edge.weight += 1;
        edge.locations.push(IndexImportedBy {
            path: absolute(root, relation.from),
            line: relation.line,
        });
    }
    Ok(IndexGraph {
        nodes: nodes.into_values().collect(),
        edges: edges.into_values().collect(),
        truncated,
    })
}

pub(crate) fn context(
    conn: &Connection,
    root: &Path,
    args: IndexContextQuery,
) -> Result<Vec<IndexContextFile>, RpcError> {
    let query = args.query.to_lowercase();
    let words: Vec<_> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|text| text.len() > 1)
        .collect();
    let mut found = BTreeMap::<String, (u32, Vec<String>)>::new();
    fn add(
        found: &mut BTreeMap<String, (u32, Vec<String>)>,
        path: String,
        reason: String,
        score: u32,
    ) {
        let entry = found.entry(path).or_default();
        if !entry.1.contains(&reason) && entry.1.len() < 6 {
            entry.0 += score;
            entry.1.push(reason);
        }
    }
    for value in rows(conn, SYMBOLS, [], symbol)? {
        if let Some(rank) = words
            .iter()
            .filter_map(|word| score(word, &value.name))
            .min()
        {
            add(
                &mut found,
                value.path,
                format!("symbol name match: {}", value.name),
                30 - u32::from(rank) * 7,
            );
        }
    }
    for path in rows(conn, "SELECT path FROM files ORDER BY path", [], |row| {
        row.get::<_, String>(0)
    })? {
        let lower = path.to_lowercase();
        if words.iter().any(|word| lower.contains(word)) {
            add(&mut found, path, "path match".into(), 12);
        }
    }
    let seeds: std::collections::BTreeSet<_> = found.keys().cloned().collect();
    for relation in relationships(conn)? {
        if let Some(to) = relation.to {
            if seeds.contains(&to) {
                add(
                    &mut found,
                    relation.from.clone(),
                    format!("imports {to}"),
                    3,
                );
            }
            if seeds.contains(&relation.from) {
                add(&mut found, to, format!("imported by {}", relation.from), 3);
            }
        }
    }
    let mut entries: Vec<_> = found.into_iter().collect();
    entries.sort_by(|(path, (score, _)), (other, (rank, _))| {
        rank.cmp(score).then_with(|| path.cmp(other))
    });
    Ok(entries
        .into_iter()
        .take(args.max_files.unwrap_or(12).min(100) as usize)
        .map(|(path, (_, reasons))| IndexContextFile {
            path: absolute(root, path),
            reasons,
        })
        .collect())
}
