use super::*;
use rusqlite::Connection;
use std::{fs, time::Instant};

fn sample(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn grammar_symbols_members_and_imports() {
    for (file, code, kinds, imports) in [
        (
            "main.rs",
            "mod utilities; pub trait Read {fn read(&self);} struct Book; enum Color { Red } type Name = String; impl Book { fn open(&self) {} } const LIMIT: u32 = 1;",
            vec![
                "module", "trait", "method", "struct", "enum", "type", "constant",
            ],
            vec!["mod utilities"],
        ),
        (
            "main.ts",
            "import {foo} from './foo'; export {other} from './other'; interface Shape {} enum Level { Low } type T = string; namespace Group { export class Box { read() {} } } const f = () => 1; let v = 2;",
            vec![
                "interface",
                "enum",
                "type",
                "module",
                "class",
                "method",
                "function",
                "variable",
            ],
            vec!["./foo", "./other"],
        ),
        (
            "main.tsx",
            "import React from 'react'; export function Screen() { return <div />; }",
            vec!["function"],
            vec!["react"],
        ),
        (
            "main.js",
            "const y = require('./other'); export class Box { read() {} }",
            vec!["constant", "class", "method"],
            vec!["./other"],
        ),
        (
            "main.py",
            "import os\nfrom . import paths\nvalue = True\nclass Reader:\n    def read(self):\n        pass\ndef run():\n    pass\n",
            vec!["variable", "class", "method", "function"],
            vec!["os", ". import paths"],
        ),
        (
            "main.go",
            "package main\nimport \"example/pkg\"\ntype Box struct {}\ntype Read interface {}\nfunc (b *Box) Open() {}\nfunc Run() {}\nconst Limit = 3\nvar current int",
            vec![
                "struct",
                "interface",
                "method",
                "function",
                "constant",
                "variable",
            ],
            vec!["example/pkg"],
        ),
    ] {
        let (symbols, edges) = parse::parse(file, code);
        for kind in kinds {
            assert!(
                symbols.iter().any(|symbol| symbol.kind == kind),
                "{file} lacks {kind}: {symbols:?}"
            );
        }
        assert_eq!(
            edges.into_iter().map(|edge| edge.raw).collect::<Vec<_>>(),
            imports,
            "{file}"
        );
        if file == "main.py" {
            let item = symbols.iter().find(|item| item.name == "read").unwrap();
            assert_eq!(item.container.as_deref(), Some("Reader"));
            assert_eq!((item.start_line, item.start_col, item.end_col), (5, 9, 13));
        }
    }
}

#[test]
fn reconcile_delta_filters_and_derived_schema() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    let db = temp.path().join("index.db");
    sample(&root, ".gitignore", b"ignored.ts\n");
    sample(&root, "ignored.ts", b"function Ignored(){}");
    sample(&root, "node_modules/mod.ts", b"function Excluded(){}");
    sample(&root, ".hidden.ts", b"export const Hidden=1;");
    sample(
        &root,
        "front/view.ts",
        b"import {Name} from '../lib';\nimport {A} from 'external';\nexport function Render(){}",
    );
    sample(&root, "lib/index.ts", b"export class Name {}");
    sample(&root, "unsafe.bin", b"\x00\xff\x00\xdf\x00");
    sample(&root, "huge.txt", &vec![b'a'; 1024 * 1024 + 1]);
    sample(&root, "rs/lib.rs", b"mod util; use crate::util::File;");
    sample(&root, "rs/util/mod.rs", b"pub struct File;");
    let exclude = EXCLUDE
        .iter()
        .map(|value| (*value).into())
        .collect::<Vec<String>>();
    let noop = |_: &str, _: u32, _: u32| {};
    database::refresh(&root, &db, &exclude, false, None, &noop).unwrap();
    let reader = database::reader(&db).unwrap();
    let status = database::status(&reader, "idle".into()).unwrap();
    assert_eq!(status.skipped.too_large, 1);
    assert_eq!(status.skipped.binary, 1);
    assert_eq!(status.files, 6);
    let deps = query::dependencies(&reader, &root, "front/view.ts").unwrap();
    assert!(
        std::path::Path::new(deps.imports[0].resolved_path.as_deref().unwrap())
            .ends_with("lib/index.ts")
    );
    assert!(deps.imports[1].resolved_path.is_none());
    assert_eq!(
        query::dependencies(&reader, &root, "rs/lib.rs")
            .unwrap()
            .imports
            .iter()
            .filter(|item| item.resolved_path.is_some())
            .count(),
        2
    );
    let graph = query::graph(
        &reader,
        &root,
        IndexGraphQuery {
            workspace_id: "test".into(),
            scope: IndexGraphScope::Named("directories".into()),
            max_nodes: Some(2),
            include_external: Some(true),
        },
    )
    .unwrap();
    assert!(graph.truncated);
    let context = || {
        query::context(
            &reader,
            &root,
            IndexContextQuery {
                workspace_id: "test".into(),
                query: "Locate Render".into(),
                max_files: Some(4),
            },
        )
        .unwrap()
    };
    assert!(std::path::Path::new(&context()[0].path).ends_with("front/view.ts"));
    assert_eq!(
        context().iter().map(|item| &item.path).collect::<Vec<_>>(),
        context().iter().map(|item| &item.path).collect::<Vec<_>>()
    );
    let previous: String = reader
        .query_row(
            "SELECT indexed_at FROM files WHERE path='lib/index.ts'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    sample(&root, "front/view.ts", b"export function RenderNow(){}");
    fs::rename(root.join(".hidden.ts"), root.join("added.ts")).unwrap();
    let paths = ["front/view.ts", ".hidden.ts", "added.ts"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    database::refresh(&root, &db, &exclude, false, Some(&paths), &noop).unwrap();
    assert_eq!(
        query::file_symbols(&reader, &root, "front/view.ts").unwrap()[0].name,
        "RenderNow"
    );
    assert_eq!(
        query::file_symbols(&reader, &root, "added.ts").unwrap()[0].name,
        "Hidden"
    );
    assert!(
        query::file_symbols(&reader, &root, ".hidden.ts")
            .unwrap()
            .is_empty()
    );
    let stable: String = reader
        .query_row(
            "SELECT indexed_at FROM files WHERE path='lib/index.ts'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(previous, stable);
    Connection::open(&db)
        .unwrap()
        .execute_batch("UPDATE index_meta SET schema_version=999;")
        .unwrap();
    database::refresh(&root, &db, &exclude, false, None, &noop).unwrap();
    assert_eq!(database::status(&reader, "idle".into()).unwrap().files, 6);
}

#[test]
#[ignore = "manual wall-clock repository measurement"]
fn measure_repository() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("index.db");
    let patterns = EXCLUDE
        .iter()
        .map(|value| (*value).into())
        .collect::<Vec<String>>();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1)))
        .build()
        .unwrap();
    let progress = |_: &str, _: u32, _: u32| {};
    let start = Instant::now();
    pool.install(|| database::refresh(&root, &db, &patterns, false, None, &progress))
        .unwrap();
    let cold = start.elapsed();
    let status = database::status(&database::reader(&db).unwrap(), "idle".into()).unwrap();
    let files = ["src/features/editor/EditorSession.ts".into()]
        .into_iter()
        .collect();
    // Simulate a stale saved hash so the event measures re-reading and parsing one actual repository file.
    Connection::open(&db).unwrap().execute("UPDATE files SET hash='benchmark-stale' WHERE path='src/features/editor/EditorSession.ts'", []).unwrap();
    let start = Instant::now();
    pool.install(|| database::refresh(&root, &db, &patterns, false, Some(&files), &progress))
        .unwrap();
    println!(
        "cold_ms={:.3} incremental_one_file_ms={:.3} files={} symbols={} imports={} resolved={}",
        cold.as_secs_f64() * 1000.,
        start.elapsed().as_secs_f64() * 1000.,
        status.files,
        status.symbols,
        status.imports,
        status.resolved_imports
    );
}
