use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::TempDir;
use tokio::sync::mpsc;
use vc_lsp::{Event, Manager, ServerSpec, SyncAction, executable, file_uri};
use vc_protocol::{ErrorCode, LspDocument, LspState};

struct Harness {
    root: TempDir,
    manager: Arc<Manager>,
    events: mpsc::UnboundedReceiver<Event>,
    spec: ServerSpec,
    binary: PathBuf,
}

impl Harness {
    fn new(command: &str, args: Vec<String>) -> Option<Self> {
        let Some(binary) = executable(command) else {
            eprintln!("Skipping verification: {command} is not on PATH");
            return None;
        };
        let (events, inbox) = mpsc::unbounded_channel();
        Some(Self {
            root: tempfile::tempdir().unwrap(),
            manager: Arc::new(Manager::new(move |event| {
                let _ = events.send(event);
            })),
            events: inbox,
            spec: ServerSpec {
                command: command.into(),
                args,
            },
            binary,
        })
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn document(&self, action: SyncAction, path: &Path, language: &str, version: u32, text: &str) {
        self.manager
            .sync(
                self.root.path().into(),
                self.spec.clone(),
                self.binary.clone(),
                action,
                LspDocument {
                    workspace_id: "test".into(),
                    path: path.to_str().unwrap().into(),
                    language_id: language.into(),
                    version,
                    text: Some(text.into()),
                },
            )
            .unwrap();
    }

    async fn ready(&mut self) -> u32 {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(server) = self.manager.status("test", &self.spec)
                    && server.state == LspState::Ready
                {
                    return server.pid.unwrap();
                }
                if let Event::Log(log) = self.events.recv().await.unwrap() {
                    eprintln!("{}", log.message);
                }
            }
        })
        .await
        .expect("language server ready")
    }

    async fn diagnostics(&mut self, expected: &str, timeout: u64) -> vc_protocol::LspDiagnostic {
        tokio::time::timeout(Duration::from_secs(timeout), async {
            loop {
                match self.events.recv().await.unwrap() {
                    Event::Diagnostics(event) => {
                        if let Some(diagnostic) = event
                            .diagnostics
                            .into_iter()
                            .find(|item| item.message.contains(expected))
                        {
                            return diagnostic;
                        }
                    }
                    Event::Log(log) => eprintln!("{}", log.message),
                    _ => {}
                }
            }
        })
        .await
        .expect("expected diagnostic")
    }

    async fn ask(&self, method: &str, path: &Path, args: Value) -> Value {
        self.manager
            .request("test", method, path, args)
            .await
            .unwrap()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.manager.stop("test");
    }
}

#[tokio::test]
async fn fake_sync_requests_timeout_cancel_and_restart() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_server.py");
    let Some(mut server) = Harness::new(
        if cfg!(windows) { "python" } else { "python3" },
        vec![script.to_str().unwrap().into()],
    ) else {
        return;
    };
    let path = server.write("file.demo", "💡one");
    server.document(SyncAction::Open, &path, "demo", 1, "💡one");
    let pid = server.ready().await;
    assert_eq!(
        server.diagnostics("💡one", 2).await.range.start.character,
        2
    );
    server.document(SyncAction::Change, &path, "demo", 2, "💡second");
    server.document(SyncAction::Change, &path, "demo", 3, "💡final");
    let latest = server.ask("fake/document", &path, json!({})).await;
    assert_eq!(latest["version"], 3);
    assert_eq!(latest["text"], "💡final");
    server.document(SyncAction::Change, &path, "demo", 2, "stale update");
    assert_eq!(server.ask("fake/document", &path, json!({})).await, latest);
    let first = server
        .manager
        .request("test", "fake/first", &path, json!({}));
    let second = async {
        while let Some(event) = server.events.recv().await {
            if matches!(event, Event::Log(log) if log.message == "first request received") {
                return server
                    .manager
                    .request("test", "fake/second", &path, json!({}))
                    .await
                    .unwrap();
            }
        }
        panic!("Fake LSP server did not acknowledge the first request");
    };
    let (first, second) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(first, second)
    })
    .await
    .unwrap();
    let first = first.unwrap();
    assert_eq!((first, second), (json!(1), json!(2)));
    let error = server
        .manager
        .request("test", "fake/timeout", &path, json!({}))
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Timeout);
    tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(event) = server.events.recv().await {
            if matches!(event, Event::Log(log) if log.message == "cancelled request") {
                return;
            }
        }
        panic!("missing cancellation");
    })
    .await
    .unwrap();
    assert!(
        server
            .manager
            .request("test", "fake/crash", &path, json!({}))
            .await
            .is_err()
    );
    assert_eq!(
        server.diagnostics("💡final", 5).await.range.start.character,
        2
    );
    assert_ne!(server.ready().await, pid);
    server.document(SyncAction::Open, &path, "demo", 1, "💡reloaded");
    let reopened = server.ask("fake/document", &path, json!({})).await;
    assert_eq!(reopened["version"], 1);
    assert_eq!(reopened["text"], "💡reloaded");
}

#[tokio::test]
async fn real_typescript_language_features() {
    let Some(mut server) = Harness::new("typescript-language-server", vec!["--stdio".into()])
    else {
        return;
    };
    server.write(
        "tsconfig.json",
        r#"{"compilerOptions":{"target":"es2022","strict":true}}"#,
    );
    let lib = server.write("lib.ts", "export const fruit = 42;\n");
    let source =
        "import { fruit } from './lib';\nconst wrong: string = fruit;\nconsole.log(fruit);\n";
    let entry = server.write("entry.ts", source);
    server.document(SyncAction::Open, &entry, "typescript", 1, source);
    server.ready().await;
    let diagnostic = server.diagnostics("not assignable", 20).await;
    assert_eq!(diagnostic.range.start.line, 1);
    assert_eq!(diagnostic.range.start.character, 6);
    let pos = json!({"position":{"line":1,"character":24}});
    let definition = server
        .ask("textDocument/definition", &entry, pos.clone())
        .await;
    let uri = file_uri(&lib).unwrap();
    assert!(
        definition
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["uri"] == uri || item["targetUri"] == uri)
    );
    let references = server
        .ask(
            "textDocument/references",
            &entry,
            json!({"position":{"line":1,"character":24},"context":{"includeDeclaration":true}}),
        )
        .await;
    assert_eq!(references.as_array().unwrap().len(), 4);
    server.document(
        SyncAction::Open,
        &lib,
        "typescript",
        1,
        "export const fruit = 42;\n",
    );
    let rename = server
        .ask(
            "textDocument/rename",
            &lib,
            json!({"position":{"line":0,"character":15},"newName":"harvest"}),
        )
        .await;
    assert!(
        rename.to_string().contains("harvest")
            && rename.to_string().contains(&uri)
            && rename.to_string().contains(&file_uri(&entry).unwrap())
    );
    let bad = "import {fruit} from './lib';\nconsole .log( fruit );\n";
    server.document(SyncAction::Change, &entry, "typescript", 2, bad);
    let changes = server
        .ask(
            "textDocument/formatting",
            &entry,
            json!({"options":{"tabSize":2,"insertSpaces":true}}),
        )
        .await;
    assert!(!changes.as_array().unwrap().is_empty());
    let code = "console.\n";
    server.document(SyncAction::Change, &entry, "typescript", 3, code);
    let completion = server
        .ask(
            "textDocument/completion",
            &entry,
            json!({"position":{"line":0,"character":8}}),
        )
        .await;
    let items = completion
        .as_array()
        .or_else(|| completion["items"].as_array())
        .unwrap();
    assert!(items.iter().any(|item| item["label"] == "log"));
}

#[tokio::test]
async fn real_rust_analyzer_diagnostics_and_definition() {
    let Some(mut server) = Harness::new("rust-analyzer", Vec::new()) else {
        return;
    };
    let probe = std::process::Command::new(&server.binary)
        .arg("--version")
        .output()
        .unwrap();
    if !probe.status.success() {
        eprintln!(
            "Skipping verification: rust-analyzer component not installed: {}",
            String::from_utf8_lossy(&probe.stderr)
        );
        return;
    }
    server.write(
        "Cargo.toml",
        "[package]\nname='lsp_fixture'\nversion='0.1.0'\nedition='2024'\n",
    );
    let text = "fn example() {}\nfn main() { example(); missing_name(); }\n";
    let file = server.write("src/main.rs", text);
    server.document(SyncAction::Open, &file, "rust", 1, text);
    server.ready().await;
    server.diagnostics("missing_name", 120).await;
    let definition = server
        .ask(
            "textDocument/definition",
            &file,
            json!({"position":{"line":1,"character":14}}),
        )
        .await;
    assert!(
        definition
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["range"]["start"]["line"] == 0
                || item["targetSelectionRange"]["start"]["line"] == 0)
    );
}
