//! The handoff package (version 2) against a real temporary Git repository and a recorded
//! event log, continuation in the source's worktree, branch and arena, rate-limit
//! classification from limit reports, the handoff offer, and metered consent at the host.
//! Every agent is a stand-in script; no vendor binary runs.

use super::*;
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, process::Command, time::Duration};

const STREAMS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/agent-streams");
const SCRIPTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../vc-agents/tests/fixtures");
const ACP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../viscosityd/tests/fixtures");

struct Repo {
    _data: tempfile::TempDir,
    _dir: tempfile::TempDir,
    bin: tempfile::TempDir,
    root: PathBuf,
    host: Arc<Host>,
    workspace_id: String,
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

async fn call(host: &Host, method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(Duration::from_secs(30), host.dispatch(method, params))
        .await
        .unwrap_or_else(|_| panic!("{method} timed out"))
}

/// A workspace that is a Git repository with one commit on `main`.
async fn repo() -> Repo {
    let data = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = vc_platform::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("README.md"), "first\n").unwrap();
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    let host = Host::new_with_memory_secrets(HostConfig {
        launch_path: Some(root.clone()),
        data_dir: data.path().into(),
        allowed_roots: None,
        remote: Default::default(),
        host_version: "test".into(),
    })
    .unwrap();
    let workspace_id = call(&host, "workspace.open", json!({ "path": root }))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    Repo {
        _data: data,
        _dir: dir,
        bin: tempfile::tempdir().unwrap(),
        root,
        host,
        workspace_id,
    }
}

impl Repo {
    fn executable(&self, name: &str, body: &str) -> PathBuf {
        let path = self.bin.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    async fn set(&self, key: &str, value: Value) {
        call(
            &self.host,
            "settings.set",
            json!({"scope":"user","key":key,"value":value}),
        )
        .await
        .unwrap();
    }

    async fn session(&self, adapter: &str) -> String {
        call(
            &self.host,
            "agents.createSession",
            json!({"workspaceId": self.workspace_id, "adapterId": adapter}),
        )
        .await
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Sends a prompt and returns the session once the turn is over.
    async fn turn(&self, session: &str, text: &str) -> Value {
        let before = call(
            &self.host,
            "agents.getSession",
            json!({"sessionId": session, "limit": 1}),
        )
        .await
        .unwrap()["session"]["lastSeq"]
            .as_u64()
            .unwrap();
        call(
            &self.host,
            "agents.send",
            json!({"sessionId": session, "text": text}),
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let value = call(
                    &self.host,
                    "agents.getSession",
                    json!({"sessionId": session, "afterSeq": before}),
                )
                .await
                .unwrap();
                let status = value["session"]["status"].as_str().unwrap().to_owned();
                if !matches!(status.as_str(), "running" | "awaitingPermission")
                    && value["events"].as_array().unwrap().iter().any(|e| {
                        matches!(e["event"]["type"].as_str(), Some("turnCompleted" | "error"))
                    })
                {
                    return value;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("turn {text:?} did not end"))
    }

    fn record(&self, session: &str, event: AgentEvent) {
        self.host.agents.record_event(session, event).unwrap();
    }
}

fn error_code(turn: &Value) -> Option<String> {
    turn["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["event"]["type"] == "error")
        .map(|e| e["event"]["code"].as_str().unwrap().to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_package_holds_a_field_exactly_when_its_source_exists() {
    let r = repo().await;
    let session = r.session("codex").await;
    let preview = |id: String| {
        let host = r.host.clone();
        async move {
            serde_json::from_value::<HandoffPackage>(
                call(&host, "agents.handoffPreview", json!({"sessionId": id}))
                    .await
                    .unwrap(),
            )
            .unwrap()
        }
    };
    // A clean repository and no events: only the working directory and its checkout.
    let empty = preview(session.clone()).await;
    let repository = empty.repository.clone().unwrap();
    assert_eq!(repository.cwd, r.root.to_str().unwrap());
    assert_eq!(repository.branch.as_deref(), Some("main"));
    assert_eq!(repository.worktree, None);
    assert_eq!(repository.head.as_ref().map(String::len), Some(40));
    assert_eq!(
        empty,
        HandoffPackage {
            version: HANDOFF_VERSION,
            repository: Some(repository),
            ..HandoffPackage::default()
        }
    );

    // The recorded event log of a turn, and real changes in the working tree.
    // A key in the working tree or a command line never leaves in the package.
    std::fs::write(
        r.root.join("README.md"),
        "first\nchanged by the agent\nkey sk-live0123456789abcdef\n",
    )
    .unwrap();
    std::fs::write(r.root.join("new.rs"), "fn main() {}\n").unwrap();
    for event in [
        AgentEvent::UserMessage {
            text: "Add a parser".into(),
            context: Vec::new(),
            proposed_by: None,
        },
        AgentEvent::Thinking {
            message_id: "t".into(),
            text: Some("HIDDEN REASONING".into()),
        },
        AgentEvent::PlanUpdated {
            entries: vec![
                AgentPlanEntry {
                    content: "Write the parser".into(),
                    status: AgentPlanStatus::Completed,
                    priority: None,
                },
                AgentPlanEntry {
                    content: "Run the tests".into(),
                    status: AgentPlanStatus::InProgress,
                    priority: None,
                },
            ],
        },
        AgentEvent::ToolStarted {
            tool_call_id: "c1".into(),
            name: "command_execution".into(),
            title: "cargo test".into(),
            input: json!({"command": "KEY=sk-live0123456789abcdef cargo test --quiet"}),
        },
        AgentEvent::ToolFinished {
            tool_call_id: "c1".into(),
            status: ToolStatus::Error,
            output: Some("test parser ... FAILED".into()),
            file_changes: vec![AgentFileChange {
                path: "src/parser.rs".into(),
                kind: AgentChangeKind::Create,
                patch: None,
            }],
            exit_code: Some(101),
        },
        AgentEvent::Error {
            code: AgentErrorCode::RateLimit,
            message: "Usage limit reached".into(),
            recoverable: true,
        },
    ] {
        r.record(&session, event);
    }
    let full = preview(session.clone()).await;
    assert_eq!(full.objective.as_deref(), Some("Add a parser"));
    assert_eq!(full.requirements, None, "one prompt is the objective only");
    assert_eq!(full.completed_steps, ["Write the parser"]);
    assert_eq!(full.remaining_work, ["Run the tests"]);
    assert_eq!(
        full.tests,
        [HandoffCommand {
            command: "KEY=[redacted] cargo test --quiet".into(),
            exit_code: Some(101),
            status: "error".into(),
            output_tail: "test parser ... FAILED".into(),
        }]
    );
    assert_eq!(
        full.known_failures,
        [
            "Usage limit reached",
            "`KEY=[redacted] cargo test --quiet` failed (exit 101)"
        ]
    );
    let changes = full.changes.clone().unwrap();
    assert_eq!(changes.stat, "M README.md\n? new.rs");
    assert!(changes.patch.contains("+changed by the agent"));
    assert!(changes.patch.contains("+key [redacted]"));
    assert!(!changes.truncated);
    assert_eq!(
        full.relevant_files,
        ["README.md", "new.rs", "src/parser.rs"]
    );
    // Nothing the user writes is invented.
    assert!(full.acceptance_criteria.is_empty());
    assert!(full.decisions.is_empty());
    assert!(full.next_actions.is_empty());
    let stored = serde_json::to_string(&full).unwrap();
    assert!(!stored.contains("HIDDEN"));
    assert!(!stored.contains("sk-live"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_review_is_handed_off_to_an_agent_that_cannot_write() {
    let r = repo().await;
    let review = call(
        &r.host,
        "agents.createSession",
        json!({"workspaceId": r.workspace_id, "adapterId": "codex", "taskKind": "review"}),
    )
    .await
    .unwrap();
    let target: AgentSession = serde_json::from_value(
        call(
            &r.host,
            "agents.handoff",
            json!({"sessionId": review["id"], "toAdapterId": "claude-code"}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(target.task_kind, TaskKind::Review);
    assert_eq!(target.permission_mode, "plan");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_receiving_agent_continues_in_the_source_worktree_branch_and_arena() {
    let r = repo().await;
    // The receiving Claude Code stand-in keeps its prompt and writes a file where it runs.
    let claude = r.executable(
        "claude",
        &format!(
            "case \"$1\" in --version) echo '2.1.0 (stand-in)'; exit 0;; auth) echo '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\"}}'; exit 0;; esac\n\
             cat > prompt.log\n\
             echo written > handed-off.txt\n\
             grep -v stream_event {STREAMS}/claude-stream.ndjson"
        ),
    );
    r.set("agents.claude.executable", json!(claude)).await;
    let tree = call(
        &r.host,
        "git.worktreeAdd",
        json!({"root": r.root, "name": "feature"}),
    )
    .await
    .unwrap();
    let tree = PathBuf::from(tree["path"].as_str().unwrap());
    let params = || -> AgentCreateParams {
        serde_json::from_value(json!({"workspaceId": r.workspace_id, "adapterId": "codex"}))
            .unwrap()
    };
    let cwd = tree.to_str().unwrap().to_owned();
    let source = r
        .host
        .agents
        .create_with_mission(params(), cwd.clone(), Some("mission-1".into()))
        .unwrap();
    r.record(
        &source.id,
        AgentEvent::UserMessage {
            text: "Implement the feature".into(),
            context: Vec::new(),
            proposed_by: None,
        },
    );
    let target = call(
        &r.host,
        "agents.handoff",
        json!({"sessionId": source.id, "toAdapterId": "claude-code",
               "edits": {"acceptanceCriteria": ["cargo test passes"],
                         "nextActions": ["Finish the feature"], "decisions": []}}),
    )
    .await
    .unwrap();
    let target: AgentSession = serde_json::from_value(target).unwrap();
    assert_eq!(target.cwd, tree.to_str().unwrap());
    assert_eq!(target.branch.as_deref(), Some("viscosity/feature"));
    assert_eq!(target.worktree.as_deref(), tree.to_str());
    // No mission driver sends the receiving session's prompts: it is the user's session, and
    // the mission link is read through its handoff record's source.
    assert_eq!(target.mission_id, None);
    assert_eq!(target.handoff_from.as_deref(), Some(source.id.as_str()));
    let package = &target.handoff.as_ref().unwrap().package;
    assert_eq!(package.acceptance_criteria, ["cargo test passes"]);
    assert_eq!(package.next_actions, ["Finish the feature"]);
    assert!(package.decisions.is_empty());

    let turn = r
        .turn(&target.id, vc_agents::handoff::CONTINUE_PROMPT)
        .await;
    assert_eq!(turn["session"]["status"], "idle");
    assert_eq!(
        std::fs::read_to_string(tree.join("handed-off.txt")).unwrap(),
        "written\n"
    );
    assert!(!r.root.join("handed-off.txt").exists());
    let prompt = std::fs::read_to_string(tree.join("prompt.log")).unwrap();
    for part in [
        "# Handoff package v2",
        "## Objective\nImplement the feature",
        "Branch: viscosity/feature",
        "## Acceptance criteria\n- cargo test passes",
        "## Next actions\n- Finish the feature",
    ] {
        assert!(prompt.contains(part), "{part} missing from {prompt}");
    }
    assert!(!prompt.contains("## Decisions"));

    // The handoff is stored and listed from both sessions, and shown in both timelines.
    for id in [&source.id, &target.id] {
        let list: HandoffList = serde_json::from_value(
            call(&r.host, "agents.handoffs", json!({"sessionId": id}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(list.handoffs.len(), 1);
        assert_eq!(list.handoffs[0].source_session_id, source.id);
        assert_eq!(list.handoffs[0].target_session_id, target.id);
        assert_eq!(list.handoffs[0].initiator, "user");
        assert_eq!(&list.handoffs[0].package, package);
        let timeline = call(
            &r.host,
            "timeline.query",
            json!({"workspaceId": r.workspace_id, "sessionId": id, "kinds": ["handoff"]}),
        )
        .await
        .unwrap();
        assert_eq!(timeline["entries"].as_array().unwrap().len(), 1);
    }

    // Handing the receiving session on keeps what the user wrote for the first handoff; the
    // continuation prompt is not taken for a new objective.
    let chained: HandoffPackage = serde_json::from_value(
        call(
            &r.host,
            "agents.handoffPreview",
            json!({"sessionId": target.id}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(chained.objective.as_deref(), Some("Implement the feature"));
    assert_eq!(chained.acceptance_criteria, ["cargo test passes"]);
    assert_eq!(chained.next_actions, ["Finish the feature"]);
    assert!(chained.relevant_files.iter().any(|f| f == "handed-off.txt"));

    // An arena contestant's replacement works in the contestant's directory, outside the
    // arena: the arena records its own contestant only.
    let contestant = r
        .host
        .agents
        .create_arena(params(), cwd, "arena-1".into())
        .unwrap();
    let replacement = call(
        &r.host,
        "agents.handoff",
        json!({"sessionId": contestant.id, "toAdapterId": "claude-code"}),
    )
    .await
    .unwrap();
    assert!(replacement["arenaId"].is_null());
    assert_eq!(replacement["cwd"], tree.to_str().unwrap());

    // A session whose directory is gone cannot be handed off.
    let gone = r.root.join("gone");
    std::fs::create_dir(&gone).unwrap();
    let orphan = r
        .host
        .agents
        .create_with_mission(params(), gone.to_str().unwrap().into(), None)
        .unwrap();
    std::fs::remove_dir(&gone).unwrap();
    let refused = call(
        &r.host,
        "agents.handoff",
        json!({"sessionId": orphan.id, "toAdapterId": "claude-code"}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, ErrorCode::NotFound);
    assert_eq!(refused.details.unwrap()["kind"], "cwd_missing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_turns_are_rate_limits_while_the_agent_reports_its_limit_used_up() {
    let r = repo().await;
    let codex = r.executable(
        "codex",
        &format!(
            "case \"$1\" in --version) echo 'codex-cli 0.172.0 (stand-in)'; exit 0;; login) echo 'Logged in using ChatGPT'; exit 0;; esac\n\
             cat > /dev/null\n\
             cat {SCRIPTED}/codex-turn-failed.ndjson"
        ),
    );
    let acp = r.executable(
        "acp-agent",
        &format!(
            "case \"$1\" in --version) echo 'stand-in 1.0'; exit 0;; status|auth) echo 'Logged in'; exit 0;; esac\n\
             exec python3 {ACP}/acp_agent.py normal"
        ),
    );
    let claude = r.executable(
        "claude",
        &format!(
            "case \"$1\" in --version) echo '2.1.0 (stand-in)'; exit 0;; auth) echo '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\"}}'; exit 0;; esac\n\
             cat > /dev/null\n\
             grep -v stream_event {STREAMS}/claude-stream.ndjson"
        ),
    );
    r.set("agents.codex.executable", json!(codex)).await;
    r.set("agents.claude.executable", json!(claude)).await;
    r.set("agents.acp.overrides", json!({"claude-acp": acp}))
        .await;
    let codex_session = r.session("codex").await;
    let acp_session = r.session("claude-acp").await;
    // No limit report: the failures are what the agents said they were.
    let first = r.turn(&codex_session, "Work.").await;
    assert_eq!(error_code(&first).as_deref(), Some("vendor_error"));
    let crashed = r.turn(&acp_session, "crash now").await;
    let acp_code = error_code(&crashed).unwrap();
    assert_ne!(acp_code, "rate_limit");

    // Each agent's own limit report says the limit is used up until a future reset.
    let reset = chrono::Utc::now().timestamp() as f64 + 3600.0;
    let report = |adapter: &str, status: &str| UsageLimit {
        adapter_id: adapter.into(),
        window: "primary".into(),
        status: Some(status.into()),
        resets_at: Some(reset),
        utilization: Some(1.0),
        observed_at: chrono::Utc::now().to_rfc3339(),
        provenance: Some(Provenance::Reported),
        current: true,
    };
    {
        let mut store = lock(&r.host.store).unwrap();
        store
            .replace_limits("codex", &[report("codex", "rate_limit_reached")])
            .unwrap();
        store
            .replace_limits("claude-code", &[report("claude-code", "rejected")])
            .unwrap();
    }
    let limited = r.turn(&codex_session, "Work again.").await;
    assert_eq!(error_code(&limited).as_deref(), Some("rate_limit"));
    let message = limited["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["event"]["type"] == "error")
        .unwrap()["event"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(message.starts_with("Scripted stand-in failure text"));
    assert!(message.contains("limit report"));
    // The ACP variant of Claude Code shares Claude Code's report.
    let acp_limited = r.turn(&acp_session, "crash again").await;
    assert_eq!(error_code(&acp_limited).as_deref(), Some("rate_limit"));

    // The offer for the limited Codex session, once Claude Code's report is gone: never its
    // own agent; a signed-in agent is offered first, then one whose sign-in state cannot be
    // read, with that reason.
    lock(&r.host.store)
        .unwrap()
        .replace_limits("claude-code", &[])
        .unwrap();
    let offer: RoutingResult = serde_json::from_value(
        call(
            &r.host,
            "routing.recommend",
            json!({"workspaceId": r.workspace_id, "sessionId": codex_session,
                   "task": {"kind": "edit", "needsFileAccess": true}}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(offer.ranked.iter().all(|row| row.adapter_id != "codex"));
    assert!(
        offer
            .ranked
            .iter()
            .any(|row| row.adapter_id == "claude-code")
    );
    let excluded = |id: &str| {
        offer
            .excluded
            .iter()
            .find(|row| row.adapter_id == id)
            .map(|row| row.reason.clone())
    };
    assert!(
        excluded("codex").is_some_and(|reason| reason.starts_with("rate limited until")),
        "{offer:?}"
    );
    assert_eq!(excluded("claude-acp"), None, "{offer:?}");
    let rank = |id: &str| offer.ranked.iter().position(|row| row.adapter_id == id);
    assert!(rank("claude-code") < rank("claude-acp"), "{offer:?}");
    let acp = &offer.ranked[rank("claude-acp").unwrap()];
    assert!(
        acp.reasons.iter().any(|r| r == "sign-in state unknown"),
        "{offer:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_metered_target_needs_consent_at_the_host_and_one_without_file_access_is_not_offered() {
    let r = repo().await;
    let base = crate::share_agents_tests::provider().await;
    let account = call(
        &r.host,
        "accounts.create",
        json!({ "provider": "openai-compatible", "alias": "Team API", "authMethod": "api_key",
                "secret": "sk-test-fixture", "baseUrl": base, "metered": true, "allowPlainHttp": true }),
    )
    .await
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    call(&r.host, "accounts.check", json!({ "id": account }))
        .await
        .unwrap();
    let adapter = format!("api:{account}");
    let source = r.session("codex").await;
    r.record(
        &source,
        AgentEvent::ToolFinished {
            tool_call_id: "w".into(),
            status: ToolStatus::Ok,
            output: None,
            file_changes: vec![AgentFileChange {
                path: "README.md".into(),
                kind: AgentChangeKind::Update,
                patch: None,
            }],
            exit_code: None,
        },
    );
    let offer: RoutingResult = serde_json::from_value(
        call(
            &r.host,
            "routing.recommend",
            json!({"workspaceId": r.workspace_id, "sessionId": source,
                   "task": {"kind": "chat", "needsFileAccess": false}}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(offer.ranked.iter().all(|row| row.adapter_id != adapter));
    assert_eq!(
        offer
            .excluded
            .iter()
            .find(|row| row.adapter_id == adapter)
            .map(|row| row.reason.as_str()),
        Some("does not support file changes, which this session used")
    );
    // Chosen anyway, by hand: the host refuses until the metered account is confirmed.
    let refused = call(
        &r.host,
        "agents.handoff",
        json!({"sessionId": source, "toAdapterId": adapter}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, ErrorCode::PermissionDenied);
    assert_eq!(refused.details.unwrap()["meteredAccount"], adapter);
    assert!(
        call(&r.host, "agents.handoffs", json!({"sessionId": source}))
            .await
            .unwrap()["handoffs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let target = call(
        &r.host,
        "agents.handoff",
        json!({"sessionId": source, "toAdapterId": adapter, "confirmMetered": true}),
    )
    .await
    .unwrap();
    assert_eq!(target["adapterId"], adapter);
}
