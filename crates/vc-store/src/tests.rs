use super::*;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn fresh_migration_and_reopen() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("state.db");
    let inspect = |store: Store| {
        let conn = store.connection;
        for table in [
            "settings",
            "workspaces",
            "recovery_buffers",
            "schema_migrations",
        ] {
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = ?1)",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exists, "{table}");
        }
        assert_eq!(
            conn.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
                .unwrap(),
            "wal"
        );
        assert_eq!(
            conn.pragma_query_value(None, "foreign_keys", |r| r.get::<_, u32>(0))
                .unwrap(),
            1
        );
        conn.query_row(
            "SELECT applied_at FROM schema_migrations WHERE version = 1",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    assert_eq!(
        inspect(Store::open(&path).unwrap()),
        inspect(Store::open(&path).unwrap())
    );
}

#[test]
fn newer_schema_is_untouched() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("state.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);
        INSERT INTO schema_migrations VALUES (100, 'future', 'later');").unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::NewerSchema { found: 100, .. })
    ));
    assert_eq!(std::fs::read(path).unwrap(), before);
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn store_round_trips_and_cascades() {
    let temp = tempdir().unwrap();
    let store = Store::open(temp.path().join("state.db")).unwrap();
    store.set("user", "key", &json!([1, 2])).unwrap();
    store.set("user", "key", &json!(true)).unwrap();
    assert_eq!(store.get_all("user").unwrap()["key"], true);
    store.remove("user", "key").unwrap();
    assert!(store.get_all("user").unwrap().is_empty());

    let workspace = store.upsert_by_root(temp.path()).unwrap();
    assert_eq!(Uuid::parse_str(&workspace.id).unwrap().get_version_num(), 4);
    assert!(
        store
            .save_state(&workspace.id, &json!({"tabs":[]}))
            .unwrap()
    );
    assert_eq!(store.upsert_by_root(temp.path()).unwrap().id, workspace.id);
    assert_eq!(store.recent(1).unwrap()[0].state, json!({"tabs":[]}));

    let entry = PutRecoveryParams {
        workspace_id: workspace.id.clone(),
        path: "file".into(),
        content: "hi".into(),
        base_hash: Some("hash".into()),
    };
    store.recovery_put(&entry).unwrap();
    assert_eq!(
        store
            .recovery_get(&workspace.id, "file")
            .unwrap()
            .unwrap()
            .content,
        "hi"
    );
    assert_eq!(
        store.recovery_list(&workspace.id).unwrap()[0]
            .base_hash
            .as_deref(),
        Some("hash")
    );
    store.recovery_delete(&workspace.id, "file").unwrap();
    assert!(store.recovery_get(&workspace.id, "file").unwrap().is_none());
    store.recovery_put(&entry).unwrap();
    store.forget(&workspace.id).unwrap();
    assert!(store.recovery_list(&workspace.id).unwrap().is_empty());
    assert!(store.recent(1).unwrap().is_empty());
}

#[test]
fn migration_two_preserves_existing_version_one_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    {
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(include_str!("../migrations/0001_init.sql"))
            .unwrap();
        connection.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);
             INSERT INTO schema_migrations VALUES (1, '0001_init.sql', 'before upgrade');
             INSERT INTO settings VALUES ('user', 'editor.fontSize', '16', 'before upgrade');",
        ).unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    assert_eq!(store.get_all("user").unwrap()["editor.fontSize"], 16);
    assert!(store.backgrounds().unwrap().is_empty());
}

#[test]
fn agent_v2_upgrade_sequence_and_workspace_cascade() {
    use vc_protocol::{AgentEvent, AgentSession, AgentStatus};
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("state.db");
    {
        let connection = Connection::open(&path).unwrap();
        connection.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);").unwrap();
        for (version, name, sql) in &MIGRATIONS[..2] {
            connection.execute_batch(sql).unwrap();
            connection
                .execute(
                    "INSERT INTO schema_migrations VALUES (?1,?2,'before')",
                    params![version, name],
                )
                .unwrap();
        }
        connection
            .execute(
                "INSERT INTO settings VALUES ('user','editor.fontSize','15','before')",
                [],
            )
            .unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    assert_eq!(store.get_all("user").unwrap()["editor.fontSize"], 15);
    let workspace = store.upsert_by_root(folder.path()).unwrap();
    let mut session = AgentSession {
        id: "test".into(),
        workspace_id: workspace.id.clone(),
        adapter_id: "claude-code".into(),
        title: "test".into(),
        model: None,
        permission_mode: "manual".into(),
        persona_id: None,
        instructions: None,
        cwd: workspace.root_path,
        vendor_session_id: None,
        status: AgentStatus::Running,
        created_at: timestamp(),
        updated_at: timestamp(),
        last_seq: 0,
        mission_id: None,
        review_of: None,
        arena_id: None,
        handoff_from: None,
        handoff: None,
        task_kind: vc_protocol::TaskKind::Edit,
        effort: None,
        lifecycle: vc_protocol::SessionLifecycle::Created,
        environment: None,
        branch: None,
        worktree: None,
        task: None,
        last_error: None,
        archived_events: 0,
    };
    store.agent_insert(&session).unwrap();
    for seq in 1..=3 {
        assert_eq!(
            store
                .agent_append(
                    &mut session,
                    &AgentEvent::Diagnostic {
                        message: "event".into()
                    }
                )
                .unwrap()
                .seq,
            seq
        );
    }
    assert_eq!(
        store
            .agent_events(&session.id, Some(1), None, 10)
            .unwrap()
            .len(),
        2
    );
    // Paging backwards: the newest events below the cursor, oldest first.
    let seqs = |before, limit| {
        store
            .agent_events(&session.id, None, before, limit)
            .unwrap()
            .iter()
            .map(|entry| entry.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(seqs(None, 2), [2, 3]);
    assert_eq!(seqs(Some(3), 10), [1, 2]);
    assert_eq!(seqs(Some(3), 1), [2]);
    assert!(seqs(Some(1), 10).is_empty());
    assert_eq!(store.active_agents().unwrap().len(), 1);
    store.forget(&workspace.id).unwrap();
    assert!(
        store
            .agent_events(&session.id, None, None, 10)
            .unwrap()
            .is_empty()
    );
    assert!(store.agent_session(&session.id).unwrap().is_none());
}

#[test]
fn mission_migration_upgrades_existing_v3_agent_sessions() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let existing = Connection::open(&file).unwrap();
    existing.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..3] {
        existing.execute_batch(sql).unwrap();
        existing
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    let seed = Store {
        connection: existing,
    };
    let workspace = seed.upsert_by_root(temp.path()).unwrap();
    seed.connection.execute("INSERT INTO agent_sessions VALUES ('agent',?1,'claude-code','Session',NULL,'plan',NULL,NULL,'/fixture',NULL,'idle','before','before',0)",[&workspace.id]).unwrap();
    drop(seed);
    let store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let agent = store.agent_session("agent").unwrap().unwrap();
    assert!(agent.mission_id.is_none());
    assert_eq!(agent.title, "Session");
    assert!(store.crews().unwrap().is_empty());
    assert!(store.missions(&workspace.id).unwrap().is_empty());
}

#[test]
fn usage_migration_preserves_v5_accounts() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let existing = Connection::open(&file).unwrap();
    existing.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..5] {
        existing.execute_batch(sql).unwrap();
        existing
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    existing.execute("INSERT INTO provider_accounts VALUES('account','ollama','existing','none',NULL,'http://localhost:11434',0,1,0,NULL,'old','old',0)",[]).unwrap();
    drop(existing);
    let store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    assert_eq!(
        store.provider_account("account").unwrap().unwrap().alias,
        "existing"
    );
    assert_eq!(
        store
            .usage_summary(vc_protocol::UsageSummaryParams {
                range: vc_protocol::UsageRange::All,
                workspace_id: None
            })
            .unwrap()
            .totals
            .turns,
        0
    );
}

#[test]
fn usage_preserves_null_zero_provenance_and_prunes_local_days() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let mut store = Store::open(temp.path().join("state.db")).unwrap();
    let workspace = store.upsert_by_root(temp.path()).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let start = AgentSession {
        id: "session".into(),
        workspace_id: workspace.id,
        adapter_id: "claude-code".into(),
        title: "Fixture".into(),
        model: None,
        permission_mode: "default".into(),
        persona_id: None,
        instructions: None,
        cwd: temp.path().display().to_string(),
        vendor_session_id: None,
        status: AgentStatus::Running,
        created_at: now.clone(),
        updated_at: now,
        last_seq: 0,
        mission_id: None,
        task_kind: TaskKind::Edit,
        review_of: None,
        arena_id: None,
        handoff_from: None,
        handoff: None,
        effort: None,
        lifecycle: vc_protocol::SessionLifecycle::Created,
        environment: None,
        branch: None,
        worktree: None,
        task: None,
        last_error: None,
        archived_events: 0,
    };
    let mut session = start;
    store.agent_insert(&session).unwrap();
    for (p, input, cost, cost_kind) in [
        (
            Provenance::Reported,
            Some(0),
            Some(0.0),
            Some(Provenance::Reported),
        ),
        (Provenance::Observed, Some(9), None, None),
        (
            Provenance::Reported,
            None,
            Some(0.2),
            Some(Provenance::Estimated),
        ),
    ] {
        store
            .agent_append(
                &mut session,
                &AgentEvent::Usage {
                    provenance: p,
                    input_tokens: input,
                    input_tokens_include_cache: None,
                    output_tokens: None,
                    cache_read_tokens: Some(3),
                    cache_write_tokens: None,
                    cost_usd: cost,
                    cost_provenance: cost_kind,
                    account_attribution: None,
                    context_window: None,
                    share: None,
                },
            )
            .unwrap();
    }
    for (state, utilization) in [("allowed", 0.1), ("allowed_warning", 0.9)] {
        store
            .agent_append(
                &mut session,
                &AgentEvent::RateLimit {
                    provenance: Provenance::Reported,
                    window: Some("five_hour".into()),
                    status: state.into(),
                    resets_at: Some(1_890_000_000.0),
                    utilization: Some(utilization),
                },
            )
            .unwrap();
    }
    assert_eq!(
        store.active_usage_sessions().unwrap().sessions[0].adapter_name,
        "Claude Code (CLI)"
    );
    store.agent_delete("session").unwrap();
    let total = store
        .usage_summary(UsageSummaryParams {
            range: UsageRange::All,
            workspace_id: None,
        })
        .unwrap()
        .totals;
    assert_eq!(total.sessions, 1);
    assert_eq!(total.turns, 3);
    assert_eq!(total.input_tokens, Some(9));
    assert_eq!(total.output_tokens, None);
    assert_eq!(total.cache_read_tokens, Some(9));
    assert_eq!(total.cost_reported_usd, Some(0.0));
    assert_eq!(total.cost_estimated_usd, Some(0.2));
    assert_eq!(total.turns_without_cost, 1);
    assert_eq!(total.token_provenance, ["observed", "reported"]);
    let daily = store.usage_daily(3).unwrap().days;
    assert!(daily[0].per_adapter.is_empty());
    assert_eq!(daily[2].date, chrono::Local::now().date_naive().to_string());
    assert_eq!(daily[2].per_adapter[0].tokens, Some(18));
    assert_eq!(store.usage_limits().unwrap().limits.len(), 1);
    assert_eq!(
        store.usage_limits().unwrap().limits[0].utilization,
        Some(0.9)
    );
    store
        .connection
        .execute(
            "INSERT INTO usage_records(ts,adapter_id,provenance,metered,cost_usd,cost_provenance)
        VALUES('2000-01-01T00:00:00Z','old','reported',1,100.0,'reported')",
            [],
        )
        .unwrap();
    session.id = "in-flight-session".into();
    session.adapter_id = "api:deleted".into();
    store.agent_insert(&session).unwrap();
    store
        .agent_append(
            &mut session,
            &AgentEvent::Usage {
                provenance: Provenance::Reported,
                input_tokens: Some(100),
                input_tokens_include_cache: Some(true),
                output_tokens: Some(4),
                cache_read_tokens: None,
                cache_write_tokens: None,
                cost_usd: Some(1.1),
                cost_provenance: Some(Provenance::Estimated),
                context_window: None,
                account_attribution: Some(UsageAttribution {
                    alias: "Deleted mid-turn".into(),
                    metered: true,
                }),
                share: None,
            },
        )
        .unwrap();
    assert_eq!(store.metered_spend().unwrap(), (1.1, 1.1));
    store
        .set("user", "privacy.usageRetentionDays", &serde_json::json!(1))
        .unwrap();
    store.prune_usage().unwrap();
    let summary = store
        .usage_summary(UsageSummaryParams {
            range: UsageRange::All,
            workspace_id: None,
        })
        .unwrap();
    assert!(!summary.rows.iter().any(|row| row.adapter_id == "old"));
    store.clear_usage().unwrap();
    assert!(store.usage_limits().unwrap().limits.is_empty());
    assert!(store.usage_daily(1).unwrap().days[0].per_adapter.is_empty());
}

#[test]
fn ssh_profiles_upgrade_v6_and_bound_connection_history() {
    use vc_protocol::{ServerOptions, SshAuth};
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..6] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    drop(earlier);
    let store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let profile = ServerOptions {
        name: "Jump".into(),
        host: "127.0.0.1".into(),
        port: 12345,
        username: "fixture".into(),
        auth_method: SshAuth::Agent,
        key_path: None,
        jump_server_id: None,
        default_dir: None,
        connect_timeout_secs: 15,
        keepalive_secs: 30,
        auto_reconnect: true,
        helper_mode: None,
    };
    store.server_save("jump", profile.clone()).unwrap();
    let mut target = profile;
    target.name = "Target".into();
    target.jump_server_id = Some("jump".into());
    store.server_save("target", target).unwrap();
    for index in 0..502 {
        store
            .server_record("target", "info", &index.to_string())
            .unwrap();
    }
    let log = store.server_log("target").unwrap();
    assert_eq!(log.len(), 500);
    assert_eq!(log[0].message, "501");
    assert_eq!(log[499].message, "2");
    store.server_delete("jump").unwrap();
    assert_eq!(
        store
            .server("target")
            .unwrap()
            .unwrap()
            .options
            .jump_server_id,
        None
    );
}

#[test]
fn checkpoint_migration_preserves_v7_server_profiles() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..7] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier.execute("INSERT INTO servers (id,name,host,username,auth_method,created_at,updated_at) VALUES ('old','Remote','localhost','fixture','agent','old','old')",[]).unwrap();
    drop(earlier);
    let store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    assert_eq!(store.server("old").unwrap().unwrap().options.name, "Remote");
    assert!(store.checkpoints("missing").unwrap().is_empty());
}

#[test]
fn helper_mode_migration_keeps_v12_profiles_on_session_mode() {
    use vc_protocol::HelperMode;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..12] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier.execute("INSERT INTO servers (id,name,host,username,auth_method,auto_reconnect,created_at,updated_at) VALUES ('old','Remote','localhost','fixture','agent',1,'old','old')",[]).unwrap();
    drop(earlier);
    let store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let old = store.server("old").unwrap().unwrap();
    assert_eq!(old.options.helper_mode, Some(HelperMode::Session));
    assert!(old.options.auto_reconnect);
    let mut options = old.options;
    options.helper_mode = Some(HelperMode::Persistent);
    let saved = store.server_save("old", options.clone()).unwrap();
    assert_eq!(saved.options.helper_mode, Some(HelperMode::Persistent));
    assert_eq!(saved.created_at, "old");
    options.name = "Fresh".into();
    options.helper_mode = None;
    let fresh = store.server_save("fresh", options).unwrap();
    assert_eq!(fresh.options.helper_mode, Some(HelperMode::Session));
    assert_eq!(
        store.servers().unwrap()[1].options.helper_mode,
        Some(HelperMode::Persistent)
    );
}

#[test]
fn project_migration_keeps_v13_profiles_and_stores_directories_per_server() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..13] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier.execute("INSERT INTO servers (id,name,host,username,auth_method,default_dir,helper_mode,created_at,updated_at) VALUES ('old','Remote','localhost','fixture','agent','/srv/app','persistent','old','old')",[]).unwrap();
    drop(earlier);
    let store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let old = store.server("old").unwrap().unwrap();
    assert_eq!(old.options.default_dir.as_deref(), Some("/srv/app"));
    assert!(store.server_projects("old").unwrap().is_empty());

    store.server_project_save("old", "/srv/app").unwrap();
    store.server_project_save("old", "/srv/site").unwrap();
    // Opening one again moves it to the front instead of adding a second row.
    store.connection.execute("UPDATE server_projects SET last_opened_at='2000-01-01T00:00:00Z' WHERE path='/srv/site'", []).unwrap();
    store.server_project_save("old", "/srv/app").unwrap();
    let paths = |store: &Store| {
        store
            .server_projects("old")
            .unwrap()
            .into_iter()
            .map(|project| project.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(paths(&store), ["/srv/app", "/srv/site"]);
    // A directory of an unknown server is not stored.
    store.server_project_save("missing", "/srv/app").unwrap();
    assert!(store.server_projects("missing").unwrap().is_empty());
    store.server_project_remove("old", "/srv/app").unwrap();
    assert_eq!(paths(&store), ["/srv/site"]);
    for index in 0..60 {
        store
            .server_project_save("old", &format!("/srv/{index:02}"))
            .unwrap();
    }
    assert_eq!(paths(&store).len(), 50);
    store.server_delete("old").unwrap();
    assert!(store.server_projects("old").unwrap().is_empty());
}

#[test]
fn session_facts_migration_keeps_v14_sessions_and_derives_every_lifecycle() {
    use vc_protocol::{
        AgentErrorCode, AgentEvent, AgentStatus, Decision, SessionLifecycle as Life,
    };
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..14] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier.execute_batch(r#"
        INSERT INTO workspaces VALUES ('w','/fixture','fixture','old','{}');
        INSERT INTO agent_sessions VALUES ('old','w','claude-code','Old',NULL,'plan',NULL,NULL,'/fixture','vendor','idle','old','old',2,NULL,NULL,NULL,'edit',NULL,NULL);
        INSERT INTO agent_events VALUES ('old',1,'old','userMessage','{"type":"userMessage","text":"Fix the parser","context":[]}');
        INSERT INTO agent_events VALUES ('old',2,'old','turnCompleted','{"type":"turnCompleted","stopReason":"end_turn","durationMs":null,"isError":false}');
    "#).unwrap();
    drop(earlier);
    let mut store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    // A session stored before the migration keeps its row and gets its derived fields.
    let old = store.agent_session("old").unwrap().unwrap();
    assert_eq!(old.effort, None);
    assert_eq!(old.lifecycle, Life::Completed);
    assert_eq!(old.task.as_deref(), Some("Fix the parser"));
    assert_eq!(old.last_error, None);

    let mut session = old.clone();
    session.id = "new".into();
    session.vendor_session_id = None;
    session.effort = Some("high".into());
    store.agent_insert(&session).unwrap();
    let mut session = store.agent_session("new").unwrap().unwrap();
    assert_eq!(session.effort.as_deref(), Some("high"));
    assert_eq!(session.lifecycle, Life::Created);
    assert_eq!(session.task, None);
    let mut step = |status, event: AgentEvent| {
        session.status = status;
        store.agent_append(&mut session, &event).unwrap();
        // What a writer holds and what a reader gets agree.
        let read = store.agent_session("new").unwrap().unwrap();
        assert_eq!(read.lifecycle, session.lifecycle);
        (session.lifecycle, session.last_error.clone())
    };
    let user = |text: &str| AgentEvent::UserMessage {
        text: text.into(),
        context: vec![],
        proposed_by: None,
    };
    let started = || AgentEvent::SessionStarted {
        vendor_session_id: "vendor".into(),
        model: None,
        permission_mode: None,
    };
    let ended = |reason: &str, is_error| AgentEvent::TurnCompleted {
        stop_reason: Some(reason.into()),
        duration_ms: None,
        is_error,
    };
    assert_eq!(
        step(AgentStatus::Running, user("First")).0,
        Life::Connecting
    );
    assert_eq!(step(AgentStatus::Running, started()).0, Life::Running);
    let request = AgentEvent::PermissionRequested {
        request_id: "r".into(),
        tool_name: "Edit".into(),
        title: "Edit".into(),
        input: json!({}),
        options: vec![],
    };
    assert_eq!(
        step(AgentStatus::AwaitingPermission, request).0,
        Life::WaitingForApproval
    );
    let resolved = AgentEvent::PermissionResolved {
        request_id: "r".into(),
        decision: Decision::Allow,
        resolved_by: None,
    };
    assert_eq!(step(AgentStatus::Running, resolved).0, Life::Running);
    assert_eq!(
        step(AgentStatus::Idle, ended("end_turn", false)).0,
        Life::Completed
    );
    // A new turn starts over: the vendor has not confirmed this one yet.
    assert_eq!(
        step(AgentStatus::Running, user("Second")).0,
        Life::Connecting
    );
    assert_eq!(
        step(AgentStatus::Idle, ended("cancelled", false)).0,
        Life::Cancelled
    );
    step(AgentStatus::Running, user("Third"));
    let error = |message: &str| AgentEvent::Error {
        code: AgentErrorCode::VendorError,
        message: message.into(),
        recoverable: true,
    };
    assert_eq!(
        step(AgentStatus::Error, error("The vendor refused")),
        (Life::Failed, Some("The vendor refused".into()))
    );
    assert_eq!(
        step(AgentStatus::Idle, ended("error", true)).0,
        Life::Failed
    );
    step(AgentStatus::Running, user("Fourth"));
    assert_eq!(
        step(AgentStatus::Interrupted, error("The host stopped")),
        (Life::Interrupted, Some("The host stopped".into()))
    );
    // The error belongs to the turn it happened in.
    assert_eq!(step(AgentStatus::Running, user("Fifth")).1, None);
    step(AgentStatus::Idle, ended("end_turn", false));
    assert_eq!(session.task.as_deref(), Some("First"));

    // Paused is a mission's state: the task is unfinished and its mission is paused.
    store.connection.execute_batch(r#"
        INSERT INTO missions (id,workspace_id,title,goal,status,base_ref,base_sha,integration_branch,integration_worktree,crew_json,options_json,created_at,updated_at)
            VALUES ('m','w','Mission','Goal','running','main','sha','b','/t','{}','{}','t','t');
        INSERT INTO mission_tasks (mission_id,key,position,title,description,depends_on_json,files_json,status,session_id)
            VALUES ('m','a',0,'Write the parser','d','[]','[]','reviewing','new');
        UPDATE agent_sessions SET mission_id='m' WHERE id='new';
    "#).unwrap();
    let life = |store: &Store| {
        let session = store.agent_session("new").unwrap().unwrap();
        assert_eq!(session.task.as_deref(), Some("Write the parser"));
        session.lifecycle
    };
    assert_eq!(life(&store), Life::Completed);
    store
        .connection
        .execute("UPDATE missions SET status='paused'", [])
        .unwrap();
    assert_eq!(life(&store), Life::Paused);
    store
        .connection
        .execute("UPDATE mission_tasks SET status='merged'", [])
        .unwrap();
    assert_eq!(life(&store), Life::Completed);

    // Recovering belongs to a client that is catching up: no stored state yields it.
    for status in [
        AgentStatus::Idle,
        AgentStatus::Running,
        AgentStatus::AwaitingPermission,
        AgentStatus::Interrupted,
        AgentStatus::Error,
    ] {
        for bits in 0..32u8 {
            let facts = crate::agents::Facts {
                turn: bits & 1 != 0,
                started: bits & 2 != 0,
                paused: bits & 4 != 0,
                ended: (bits & 8 != 0).then_some((bits & 16 != 0, bits & 1 != 0)),
            };
            assert_ne!(crate::agents::lifecycle(status, facts), Life::Recovering);
        }
    }
}

#[test]
fn devin_migration_keeps_v15_accounts_and_tracks_cloud_sessions() {
    use vc_protocol::{DevinPullRequest, DevinSession, Provenance, SessionLifecycle};
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..15] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier.execute("INSERT INTO provider_accounts VALUES('old','ollama','existing','none',NULL,'http://localhost:11434',0,1,0,NULL,'old','old',0)",[]).unwrap();
    drop(earlier);
    let store = Store::open(&file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let mut old = store.provider_account("old").unwrap().unwrap();
    assert_eq!((old.alias.as_str(), &old.org_id), ("existing", &None));
    assert!(store.devin_sessions().unwrap().is_empty());

    old.id = "devin".into();
    old.alias = "Team Devin".into();
    old.provider = "devin".into();
    old.org_id = Some("org-1".into());
    store.save_provider_account(&old).unwrap();
    assert_eq!(
        store
            .provider_account("devin")
            .unwrap()
            .unwrap()
            .org_id
            .as_deref(),
        Some("org-1")
    );
    let seen = |id: &str, status: &str, detail: Option<&str>| DevinSession {
        id: None,
        account_id: "devin".into(),
        session_id: id.into(),
        url: format!("https://app.devin.ai/sessions/{id}"),
        title: Some("Fix it".into()),
        prompt: Some("Fix the bug".into()),
        status: status.into(),
        status_detail: detail.map(str::to_owned),
        lifecycle: None,
        environment: String::new(),
        acus_consumed: None,
        acus_provenance: None,
        created_at: Some("2026-05-28T20:26:40+00:00".into()),
        updated_at: None,
        pull_requests: Vec::new(),
        structured_output: Some(json!({"not": "kept"})),
        polled_at: None,
        poll_error: None,
    };
    let created = store
        .devin_track(&seen("devin-1", "new", None), true, &crate::now())
        .unwrap();
    assert_eq!(created.lifecycle, Some(SessionLifecycle::Created));
    assert_eq!(created.environment, "Devin cloud");
    assert_eq!(
        (created.acus_consumed, created.acus_provenance),
        (None, None)
    );
    assert!(created.structured_output.is_none() && created.polled_at.is_some());
    let column = |name: &str, id: &str| {
        store
            .connection
            .query_row(
                &format!("SELECT {name} FROM devin_sessions WHERE session_id=?1"),
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .unwrap()
    };
    assert!(column("confirmed_at", "devin-1").is_some());
    assert_eq!(column("acus_provenance", "devin-1"), None);

    // A later answer updates the row in place and keeps the prompt this app sent.
    let mut later = seen("devin-1", "running", Some("working"));
    later.prompt = None;
    later.acus_consumed = Some(1.5);
    later.pull_requests = vec![DevinPullRequest {
        url: "https://github.com/acme/widgets/pull/1".into(),
        state: Some("open".into()),
    }];
    assert!(
        store
            .devin_seen(&seen("devin-9", "running", None), &crate::now())
            .unwrap()
            .is_none()
    );
    // An answer to a request sent before the stored one is not kept.
    let stale = crate::now();
    let updated = store.devin_seen(&later, &crate::now()).unwrap().unwrap();
    let older = store
        .devin_seen(&seen("devin-1", "new", None), &stale)
        .unwrap()
        .unwrap();
    assert_eq!(older.status, "running");
    assert_eq!(updated.id, created.id);
    assert_eq!(updated.prompt.as_deref(), Some("Fix the bug"));
    assert_eq!(updated.lifecycle, Some(SessionLifecycle::Running));
    assert_eq!(
        (updated.acus_consumed, updated.acus_provenance),
        (Some(1.5), Some(Provenance::Reported))
    );
    assert_eq!(
        column("acus_provenance", "devin-1").as_deref(),
        Some("reported")
    );
    assert_eq!(updated.pull_requests[0].state.as_deref(), Some("open"));

    // A pinned session records no spend confirmation; a failed poll keeps the last answer.
    store
        .devin_track(
            &seen("devin-2", "suspended", Some("inactivity")),
            false,
            &crate::now(),
        )
        .unwrap();
    assert_eq!(column("confirmed_at", "devin-2"), None);
    store
        .devin_poll_failed("devin", "devin-1", "Slow down", &stale)
        .unwrap();
    assert_eq!(column("poll_error", "devin-1"), None, "a stale failure");
    store
        .devin_poll_failed("devin", "devin-1", "Slow down", &crate::now())
        .unwrap();
    let failed = store.devin_session("devin", "devin-1").unwrap().unwrap();
    assert_eq!(
        (failed.status.as_str(), failed.poll_error.as_deref()),
        ("running", Some("Slow down"))
    );
    assert!(
        store
            .devin_seen(&later, &crate::now())
            .unwrap()
            .unwrap()
            .poll_error
            .is_none()
    );

    // Only sessions that may still change by themselves, of enabled accounts, are polled.
    let active = |store: &Store| {
        store
            .devin_active()
            .unwrap()
            .into_iter()
            .map(|session| session.session_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(active(&store), ["devin-1"]);
    // A finished session waits for the user: it is not polled.
    store
        .devin_seen(&seen("devin-1", "running", Some("finished")), &crate::now())
        .unwrap();
    assert!(active(&store).is_empty());
    // A message wakes a settled session until an answer shows it active or ended.
    store.devin_wake("devin", "devin-2").unwrap();
    assert_eq!(active(&store), ["devin-2"]);
    let suspended = seen("devin-2", "suspended", Some("inactivity"));
    store.devin_seen(&suspended, &crate::now()).unwrap();
    assert_eq!(active(&store), ["devin-2"], "still suspended: still asked");
    store
        .devin_seen(&seen("devin-2", "running", Some("working")), &crate::now())
        .unwrap();
    store.devin_seen(&suspended, &crate::now()).unwrap();
    assert!(active(&store).is_empty(), "resumed, then settled again");
    store.devin_wake("devin", "devin-2").unwrap();
    store
        .devin_seen(&seen("devin-2", "exit", None), &crate::now())
        .unwrap();
    assert!(active(&store).is_empty(), "ended for good");
    store
        .devin_seen(&seen("devin-1", "running", Some("working")), &crate::now())
        .unwrap();
    assert_eq!(active(&store), ["devin-1"]);
    old.enabled = false;
    store.save_provider_account(&old).unwrap();
    assert!(active(&store).is_empty());
    assert_eq!(store.devin_sessions().unwrap().len(), 2);

    drop(store);
    let reopened = Store::open(&file).unwrap();
    assert_eq!(reopened.devin_sessions().unwrap().len(), 2);
    assert!(reopened.devin_untrack("devin", "devin-2").unwrap());
    assert!(!reopened.devin_untrack("devin", "devin-2").unwrap());
    // Deleting the account removes what was tracked for it.
    reopened.delete_provider_account("devin").unwrap();
    assert!(reopened.devin_sessions().unwrap().is_empty());
}

#[test]
fn usage_provenance_migration_corrects_v16_codex_tokens_and_claude_costs() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..16] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    // What a v16 host stored: the captured Codex turn without the cache flag, and Claude
    // Code's price-list cost labelled as reported.
    earlier
        .execute_batch(
            "INSERT INTO usage_records(ts,session_id,adapter_id,provenance,input_tokens,output_tokens,cache_read_tokens)
                VALUES('2026-11-30T10:00:00Z','c','codex','reported',17253,5,13952);
            INSERT INTO usage_records(ts,session_id,adapter_id,provenance,input_tokens,output_tokens,cost_usd,cost_provenance)
                VALUES('2026-11-30T10:00:00Z','a','claude-code','reported',0,2,0.25,'reported');",
        )
        .unwrap();
    drop(earlier);
    let store = Store::open(&file).unwrap();
    let summary = store
        .usage_summary(UsageSummaryParams {
            range: UsageRange::All,
            workspace_id: None,
        })
        .unwrap();
    assert_eq!(summary.total_tokens, Some(17258 + 2));
    let claude = summary
        .rows
        .iter()
        .find(|row| row.adapter_id == "claude-code")
        .unwrap();
    assert_eq!(
        (claude.cost_reported_usd, claude.cost_estimated_usd),
        (None, Some(0.25))
    );
}

#[test]
fn usage_provenance_migration_keeps_v16_snapshots_and_expires_limits_after_reset() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..16] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    // A snapshot a v16 host stored from Claude Code's stream, whose window has since reset.
    earlier
        .execute(
            "INSERT INTO rate_limit_snapshots VALUES('claude-code','five_hour','allowed',1000,0.5,'2001-09-09T01:00:00Z')",
            [],
        )
        .unwrap();
    drop(earlier);
    let mut store = Store::open(&file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let old = &store.usage_limits().unwrap().limits[0];
    assert_eq!(old.provenance, Some(Provenance::Reported));
    assert!(!old.current, "a snapshot past its reset is not current");
    assert_eq!(old.observed_at, "2001-09-09T01:00:00Z");

    let future = (chrono::Utc::now().timestamp() + 3600) as f64;
    store
        .replace_limits(
            "codex",
            &[UsageLimit {
                adapter_id: "codex".into(),
                window: "primary (5h)".into(),
                status: None,
                resets_at: Some(future),
                utilization: Some(0.4),
                observed_at: "2026-12-01T10:00:00Z".into(),
                provenance: Some(Provenance::Reported),
                current: false,
            }],
        )
        .unwrap();
    let codex = store
        .usage_limits()
        .unwrap()
        .limits
        .into_iter()
        .find(|limit| limit.adapter_id == "codex")
        .unwrap();
    assert!(codex.current);
    assert_eq!(
        (codex.resets_at, codex.utilization),
        (Some(future), Some(0.4))
    );
    // A later complete report without that window removes it; other adapters keep theirs.
    store.replace_limits("codex", &[]).unwrap();
    let left = store.usage_limits().unwrap().limits;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].adapter_id, "claude-code");

    // A turn without a usage report is counted as locally measured with unknown tokens; a
    // turn with one is not counted twice.
    let workspace = store.upsert_by_root(temp.path()).unwrap();
    let mut session: AgentSession = serde_json::from_value(json!({
        "id":"acp","workspaceId":workspace.id,"adapterId":"cursor-acp","title":"t",
        "permissionMode":"default","cwd":"/","status":"idle","createdAt":"x","updatedAt":"x","lastSeq":0
    }))
    .unwrap();
    store.agent_insert(&session).unwrap();
    let user = AgentEvent::UserMessage {
        text: "hi".into(),
        context: vec![],
        proposed_by: None,
    };
    let done = AgentEvent::TurnCompleted {
        stop_reason: None,
        duration_ms: None,
        is_error: false,
    };
    let cancelled = AgentEvent::TurnCompleted {
        stop_reason: Some("cancelled".into()),
        duration_ms: None,
        is_error: false,
    };
    // A cancelled turn is not counted: on a metered account it would read as unpriced.
    for event in [&user, &done, &user, &done, &user, &cancelled] {
        store.agent_append(&mut session, event).unwrap();
    }
    // A Codeshare guest's funded turn without a usage report stays the guest's.
    let funded = AgentEvent::UserMessage {
        text: "hi".into(),
        context: vec![],
        proposed_by: Some(ProposedBy {
            share_id: "share".into(),
            guest_id: "guest".into(),
            guest_name: "g".into(),
            host_name: "h".into(),
            direct: true,
        }),
    };
    session.id = "funded".into();
    store.agent_insert(&session).unwrap();
    for event in [&funded, &done] {
        store.agent_append(&mut session, event).unwrap();
    }
    assert_eq!(store.share_usage("share", "guest").unwrap().0, 1);
    session.id = "claude".into();
    session.adapter_id = "claude-code".into();
    store.agent_insert(&session).unwrap();
    store.agent_append(&mut session, &user).unwrap();
    store
        .agent_append(
            &mut session,
            &AgentEvent::Usage {
                provenance: Provenance::Reported,
                input_tokens: Some(10),
                input_tokens_include_cache: None,
                output_tokens: Some(2),
                cache_read_tokens: None,
                cache_write_tokens: None,
                cost_usd: Some(0.5),
                cost_provenance: Some(Provenance::Estimated),
                account_attribution: None,
                context_window: None,
                share: None,
            },
        )
        .unwrap();
    store.agent_append(&mut session, &done).unwrap();
    store
        .agent_append(
            &mut session,
            &AgentEvent::Error {
                code: AgentErrorCode::RateLimit,
                message: "limit".into(),
                recoverable: true,
            },
        )
        .unwrap();
    let summary = store
        .usage_summary(UsageSummaryParams {
            range: UsageRange::All,
            workspace_id: None,
        })
        .unwrap();
    let acp = summary
        .rows
        .iter()
        .find(|row| row.adapter_id == "cursor-acp")
        .unwrap();
    assert_eq!((acp.sessions, acp.turns), (2, 3));
    assert_eq!(acp.turns_without_cost, 3);
    assert_eq!(
        (acp.input_tokens, acp.output_tokens, acp.cost_reported_usd),
        (None, None, None)
    );
    assert!(acp.token_provenance.is_empty());
    let claude = summary
        .rows
        .iter()
        .find(|row| row.adapter_id == "claude-code")
        .unwrap();
    assert_eq!(claude.turns, 1);
    // A price-list cost is never in the reported column.
    assert_eq!(
        (claude.cost_reported_usd, claude.cost_estimated_usd),
        (None, Some(0.5))
    );
    let today = store.usage_daily(1).unwrap().days.remove(0).per_adapter;
    let tokens = |id: &str| {
        today
            .iter()
            .find(|row| row.adapter_id == id)
            .map(|row| (row.tokens, row.turns))
    };
    assert_eq!(tokens("cursor-acp"), Some((None, 3)));
    assert_eq!(tokens("claude-code"), Some((Some(12), 1)));
    let facts = store.adapter_facts().unwrap();
    assert!(facts["cursor-acp"].last_success_at.is_some());
    assert!(facts["cursor-acp"].last_rate_limit_error_at.is_none());
    assert!(facts["claude-code"].last_rate_limit_error_at.is_some());

    // Devin accounts get a row of reported ACUs; an account with no figure has none.
    let mut account: ProviderAccount = serde_json::from_value(json!({
        "id":"devin","provider":"devin","alias":"Team Devin","authMethod":"api_key","envVar":null,
        "baseUrl":"https://api.devin.ai","enabled":true,"metered":false,"priority":0,
        "hasSecret":true,"status":null,"createdAt":"x","updatedAt":"x","allowPlainHttp":false
    }))
    .unwrap();
    store.save_provider_account(&account).unwrap();
    account.id = "devin-empty".into();
    account.alias = "Unused Devin".into();
    store.save_provider_account(&account).unwrap();
    let mut seen: DevinSession = serde_json::from_value(json!({
        "id":null,"accountId":"devin","sessionId":"devin-1","url":"https://app.devin.ai/sessions/devin-1",
        "title":null,"prompt":null,"status":"running","statusDetail":null,"lifecycle":null,"environment":"",
        "acusConsumed":2.5,"acusProvenance":"reported","createdAt":null,"updatedAt":null,
        "pullRequests":[],"structuredOutput":null,"polledAt":null,"pollError":null
    }))
    .unwrap();
    store.devin_track(&seen, false, &crate::now()).unwrap();
    seen.session_id = "devin-2".into();
    seen.acus_consumed = None;
    store.devin_track(&seen, false, &crate::now()).unwrap();
    let cloud = store
        .usage_summary(UsageSummaryParams {
            range: UsageRange::Days7,
            workspace_id: None,
        })
        .unwrap()
        .cloud;
    assert_eq!(cloud.len(), 2);
    assert_eq!(
        (cloud[0].account_name.as_str(), cloud[0].sessions),
        ("Team Devin", 2)
    );
    assert_eq!(
        (cloud[0].acus_consumed, cloud[0].acus_provenance),
        (Some(2.5), Some(Provenance::Reported))
    );
    assert_eq!(
        (
            cloud[1].sessions,
            cloud[1].acus_consumed,
            cloud[1].acus_provenance
        ),
        (0, None, None)
    );

    store
        .spending_override(&session, "daily", 5.0, 6.25)
        .unwrap();
    assert_eq!(
        store.spending_overrides("claude").unwrap(),
        [("daily".to_owned(), 5.0, 6.25)]
    );
}

#[test]
fn handoff_migration_keeps_v17_handoffs_and_lists_new_ones_from_both_sessions() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..17] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    // A v17 handoff: the passport JSON column, without the package.
    earlier.execute_batch(r#"
        INSERT INTO workspaces VALUES ('w','/fixture','fixture','old','{}');
        INSERT INTO agent_sessions VALUES ('a','w','codex','A',NULL,'plan',NULL,NULL,'/fixture/tree','vendor','error','2026-11-30T10:00:00Z','old',0,NULL,NULL,NULL,'edit',NULL,'arena-1',NULL);
        INSERT INTO agent_sessions VALUES ('b','w','claude-code','B',NULL,'plan',NULL,NULL,'/fixture/tree',NULL,'idle','2026-11-30T11:00:00Z','old',0,NULL,'a','{"objective":"Fix it","messages":[],"droppedMessages":0,"files":[],"lastError":null,"markdown":"Old passport","sourceAdapterId":"codex","sourceAdapterName":"Codex"}','edit',NULL,'arena-1',NULL);
    "#).unwrap();
    drop(earlier);
    let mut store = Store::open(&file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let old = store.agent_session("b").unwrap().unwrap();
    let passport = old.handoff.unwrap();
    assert_eq!(passport.objective, "Fix it");
    assert_eq!(passport.package, HandoffPackage::default());
    assert!(store.handoffs("b").unwrap().is_empty());

    let mut target = store.agent_session("a").unwrap().unwrap();
    target.id = "c".into();
    target.adapter_id = "claude-code".into();
    target.handoff_from = Some("a".into());
    target.status = AgentStatus::Idle;
    target.created_at = "2026-11-30T12:00:00Z".into();
    let record = HandoffRecord {
        id: "h".into(),
        source_session_id: "a".into(),
        target_session_id: "c".into(),
        package: HandoffPackage {
            version: HANDOFF_VERSION,
            objective: Some("Finish the parser".into()),
            ..HandoffPackage::default()
        },
        created_at: target.created_at.clone(),
        initiator: "fallback".into(),
    };
    store.handoff_insert(&target, &record).unwrap();
    // Both handed-off sessions work in /fixture/tree; the source "a" is not counted.
    for dir in ["/fixture/tree", "/fixture/tree/", "/fixture"] {
        assert_eq!(store.handed_off_into(dir).unwrap(), ["B", "A"], "{dir}");
    }
    assert!(store.handed_off_into("/fixture/tre").unwrap().is_empty());
    // A mission's planner and a task's reviewer must stay read-only when handed off.
    store.connection.execute_batch(r#"
        INSERT INTO missions VALUES ('m','w','M','g','completed','main','0','int','/fixture/int','{}','{}',NULL,NULL,'t','t','a',NULL);
        INSERT INTO mission_tasks(mission_id,key,position,title,description,depends_on_json,files_json,status,session_id,review_session_id)
            VALUES ('m','t1',0,'T','d','[]','[]','merged','impl','b');
    "#).unwrap();
    for (id, reader) in [("a", true), ("b", true), ("impl", false), ("c", false)] {
        assert_eq!(store.is_mission_reader(id).unwrap(), reader, "{id}");
    }
    for id in ["a", "c"] {
        let listed = store.handoffs(id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].package, record.package);
        assert_eq!(listed[0].initiator, "fallback");
        let timeline = store
            .timeline(TimelineQuery {
                workspace_id: Some("w".into()),
                kinds: Some(vec!["handoff".into()]),
                text: None,
                session_id: Some(id.into()),
                mission_id: None,
                before: None,
                before_id: None,
                limit: None,
            })
            .unwrap();
        assert_eq!(timeline.entries.len(), 1, "{id}");
        assert_eq!(timeline.entries[0].title, "Handoff codex → claude-code");
        assert_eq!(timeline.entries[0].session_id.as_deref(), Some(id));
    }
    // An unknown initiator is refused by the schema.
    let mut other = record.clone();
    other.id = "h2".into();
    other.initiator = "agent".into();
    target.id = "d".into();
    assert!(store.handoff_insert(&target, &other).is_err());
    assert!(store.agent_session("d").unwrap().is_none(), "rolled back");
    // Deleting either session removes the record.
    store.agent_delete("a").unwrap();
    assert!(store.handoffs("c").unwrap().is_empty());
}

#[test]
fn task_spec_migration_keeps_v18_tasks_and_stores_the_task_contract() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..18] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    let crew = r#"{"planner":{"adapterId":"claude-code","model":null,"permissionMode":"plan","instructions":null},"implementers":[],"reviewer":null}"#;
    earlier.execute_batch(&format!(r#"
        INSERT INTO workspaces VALUES ('w','/fixture','fixture','old','{{}}');
        INSERT INTO missions VALUES ('m','w','M','g','running','main','0','int','/fixture/int','{crew}','{{"maxParallel":2,"approvePlan":true,"approveMerges":true,"validation":null,"maxReviewRounds":1}}',NULL,NULL,'t','t',NULL,NULL);
        INSERT INTO mission_tasks(mission_id,key,position,title,description,depends_on_json,files_json,status)
            VALUES ('m','t1',0,'T','d','[]','["a.txt"]','pending');
    "#)).unwrap();
    drop(earlier);
    let mut store = Store::open(&file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let mut details = store.mission_get("m").unwrap().unwrap();
    let task = &mut details.tasks[0];
    assert!(task.spec.is_empty());
    assert_eq!((task.auto_retries, task.out_of_scope.len()), (0, 0));
    // An old mission has no turn timeouts stored: the defaults apply.
    assert_eq!(details.mission.options.turn_timeout(1), TURN_TIMEOUTS[1]);
    let task = &mut details.tasks[0];
    task.spec.scope = vec!["src".into()];
    task.spec.priority = 3;
    task.spec.completion = Some(MissionCompletion::ReviewApproval);
    task.auto_retries = 1;
    task.out_of_scope = vec!["docs/x.md".into()];
    task.previous_sessions = vec!["s1".into()];
    let mut entry = MissionEntry {
        seq: 0,
        ts: "t".into(),
        task_key: None,
        kind: "k".into(),
        message: "m".into(),
    };
    store
        .mission_save(&details.mission, &details.tasks, &mut entry, None)
        .unwrap();
    let task = &store.mission_get("m").unwrap().unwrap().tasks[0];
    assert_eq!(task.spec.scope, ["src"]);
    assert_eq!(task.spec.priority, 3);
    assert!(matches!(
        task.spec.completion,
        Some(MissionCompletion::ReviewApproval)
    ));
    assert_eq!(task.auto_retries, 1);
    assert_eq!(task.out_of_scope, ["docs/x.md"]);
    assert_eq!(task.previous_sessions, ["s1"]);
    assert_eq!(store.open_missions().unwrap().len(), 1);
}

#[test]
fn overview_migration_keeps_v19_sessions_and_pages_active_and_recent_agents() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..19] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    let now = timestamp();
    let session = |id: &str, workspace: &str, status: &str, created: &str, updated: &str| {
        format!("INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at)
            VALUES('{id}','{workspace}','codex','T','default','/nowhere','{status}','{created}','{updated}');")
    };
    earlier
        .execute_batch(&format!(
            "INSERT INTO workspaces VALUES ('w','/a','a','old','{{}}');
             INSERT INTO workspaces VALUES ('v','/b','b','old','{{}}');
             {}{}{}{}",
            session(
                "old",
                "w",
                "idle",
                "2020-01-01T00:00:00Z",
                "2020-01-01T00:00:00Z"
            ),
            session(
                "waiting",
                "w",
                "awaiting_permission",
                "2020-01-02T00:00:00Z",
                "2020-01-02T00:00:00Z"
            ),
            session("recent", "v", "idle", "2020-01-03T00:00:00Z", &now),
            session("newest", "w", "running", "2020-01-04T00:00:00Z", &now),
        ))
        .unwrap();
    for (seq, kind, payload) in [
        (
            1,
            "userMessage",
            json!({"type":"userMessage","text":"Fix the build","context":[]}),
        ),
        (
            2,
            "toolStarted",
            json!({"type":"toolStarted","toolCallId":"a","name":"Bash","title":"cargo build","input":{}}),
        ),
        (
            3,
            "toolFinished",
            json!({"type":"toolFinished","toolCallId":"a","status":"ok","fileChanges":[{"path":"src/lib.rs","kind":"update"}]}),
        ),
        (
            4,
            "toolStarted",
            json!({"type":"toolStarted","toolCallId":"b","name":"Read","title":"","input":{}}),
        ),
        (
            5,
            "permissionRequested",
            json!({"type":"permissionRequested","requestId":"r1","toolName":"Bash","title":"Allow rm","input":{},"options":[]}),
        ),
    ] {
        earlier
            .execute(
                "INSERT INTO agent_events VALUES ('waiting',?1,'2020-01-02T00:00:00Z',?2,?3)",
                params![seq, kind, payload.to_string()],
            )
            .unwrap();
    }
    earlier.execute("INSERT INTO usage_records(ts,session_id,adapter_id,provenance,input_tokens,output_tokens,cost_usd,cost_provenance)
        VALUES('t','waiting','codex','reported',10,5,0.5,'estimated'),('t','waiting','codex','reported',3,NULL,NULL,NULL)", []).unwrap();
    drop(earlier);
    let store = Store::open(&file).unwrap();
    for index in [
        "agent_sessions_by_created",
        "usage_records_by_session",
        "arena_contestants_by_session",
    ] {
        let exists: bool = store
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",
                [index],
                |r| r.get(0),
            )
            .unwrap();
        assert!(exists, "{index}");
    }
    let query = |before: Option<(&str, &str)>, limit, ids: Option<Vec<String>>| {
        let (items, more) = store
            .agent_overview(&OverviewQuery {
                before: before.map(|(ts, _)| ts.into()),
                before_id: before.map(|(_, id)| id.into()),
                limit,
                ids,
                workspace_id: None,
            })
            .unwrap();
        (
            items.into_iter().map(|item| item.row).collect::<Vec<_>>(),
            more,
        )
    };
    // Active or recent agents, newest first, across workspaces; the idle old one is left out.
    let (rows, more) = query(None, 50, None);
    let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["newest", "recent", "waiting"]);
    assert!(!more);
    // One workspace's agents only, paged within it.
    let (scoped, scoped_more) = store
        .agent_overview(&OverviewQuery {
            before: None,
            before_id: None,
            limit: 1,
            ids: None,
            workspace_id: Some("w".into()),
        })
        .unwrap();
    assert_eq!(
        scoped
            .iter()
            .map(|item| item.row.id.as_str())
            .collect::<Vec<_>>(),
        ["newest"]
    );
    assert!(scoped_more);
    let (first, more) = query(None, 2, None);
    assert!(more);
    let last = first.last().unwrap();
    let (rest, more) = query(Some((&last.created_at, &last.id)), 2, None);
    assert_eq!(
        rest.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["waiting"]
    );
    assert!(!more);
    let waiting = &rest[0];
    assert_eq!(waiting.source, AgentSource::Standalone);
    assert_eq!(
        waiting.lifecycle,
        Some(SessionLifecycle::WaitingForApproval)
    );
    assert_eq!(waiting.task.as_deref(), Some("Fix the build"));
    assert!(waiting.milestones.is_none());
    let actions: Vec<_> = waiting
        .actions
        .iter()
        .map(|a| (a.kind.as_str(), a.title.as_str()))
        .collect();
    assert_eq!(
        actions,
        [
            ("tool", "Read"),
            ("file_edit", "src/lib.rs"),
            ("command", "cargo build")
        ]
    );
    let pending = waiting.pending_permission.as_ref().unwrap();
    assert_eq!(
        (pending.request_id.as_str(), pending.title.as_str()),
        ("r1", "Allow rm")
    );
    let usage = waiting.usage.as_ref().unwrap();
    assert_eq!(
        (usage.input_tokens, usage.output_tokens),
        (Some(13), Some(5))
    );
    assert_eq!(usage.cost_usd, Some(0.5));
    assert_eq!(usage.cost_provenance, Some(Provenance::Estimated));
    assert_eq!(
        waiting.turn_started_at.as_deref(),
        Some("2020-01-02T00:00:00Z")
    );
    assert!(rows[0].usage.is_none());
    // Asked by id, an old row is returned too; a deleted one is not.
    let (rows, _) = query(None, 50, Some(vec!["old".into(), "gone".into()]));
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["old"]
    );
    // Asked by id, the rows are read by primary key, not by scanning every session.
    let plan: Vec<String> = store
        .connection
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {} WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY created_at DESC, id DESC",
            crate::agents::SESSION
        ))
        .unwrap()
        .query_map(["[\"old\"]"], |r| r.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|step| step.starts_with("SEARCH agent_sessions")),
        "{plan:?}"
    );
    assert!(
        !plan
            .iter()
            .any(|step| step.starts_with("SCAN agent_sessions")),
        "{plan:?}"
    );
    // A merged arena contestant's merge commit has a column.
    store
        .connection
        .prepare("SELECT merge_sha FROM arena_contestants")
        .unwrap();
    // A shadow review and a tracked Devin cloud session are rows too, without a pipeline.
    store
        .connection
        .execute_batch(&format!(
            "INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at,review_of,task_kind)
               VALUES('review','w','codex','Review','read-only','/nowhere','idle','2020-01-05T00:00:00Z','{now}','newest','review');
             INSERT INTO provider_accounts (id,provider,alias,auth_method,metered,created_at,updated_at)
               VALUES('acct','devin','Team Devin','api_key',1,'t','t');"
        ))
        .unwrap();
    store
        .devin_track(
            &DevinSession {
                id: None,
                account_id: "acct".into(),
                session_id: "d1".into(),
                url: "https://app.devin.ai/sessions/d1".into(),
                title: Some("Port the parser".into()),
                prompt: None,
                status: "running".into(),
                status_detail: None,
                lifecycle: None,
                environment: String::new(),
                acus_consumed: Some(1.5),
                acus_provenance: None,
                created_at: Some("2020-01-06T00:00:00Z".into()),
                updated_at: None,
                pull_requests: Vec::new(),
                structured_output: None,
                polled_at: None,
                poll_error: None,
            },
            true,
            &crate::now(),
        )
        .unwrap();
    let (rows, _) = query(None, 50, None);
    let review = rows.iter().find(|row| row.id == "review").unwrap();
    assert_eq!(review.source, AgentSource::Review);
    assert!(review.milestones.is_none() && review.role.is_none());
    let devin = rows.iter().find(|row| row.id == "devin:acct:d1").unwrap();
    assert_eq!(devin.source, AgentSource::Devin);
    assert_eq!(devin.environment.as_deref(), Some("Devin cloud"));
    assert_eq!(devin.task.as_deref(), Some("Port the parser"));
    assert_eq!(devin.usage.as_ref().and_then(|u| u.acus), Some(1.5));
    assert!(devin.milestones.is_none() && devin.files.is_none());
    let (rows, _) = query(None, 50, Some(vec!["devin:acct:d1".into()]));
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["devin:acct:d1"]
    );
    // The activity timeline reads every workspace when none is named.
    let timeline = |workspace: Option<&str>| {
        store
            .timeline(TimelineQuery {
                workspace_id: workspace.map(str::to_owned),
                kinds: Some(vec!["command".into()]),
                text: None,
                session_id: None,
                mission_id: None,
                before: None,
                before_id: None,
                limit: None,
            })
            .unwrap()
            .entries
            .into_iter()
            .map(|entry| entry.workspace_id)
            .collect::<Vec<_>>()
    };
    // Each entry names its workspace, so a mixed list can tell which ones this one can open.
    assert_eq!(timeline(Some("v")), Vec::<String>::new());
    assert_eq!(timeline(None), ["w"]);
}

#[test]
fn audit_migration_keeps_v20_sessions_and_records_permission_answers_past_deletion() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..20] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier
        .execute_batch(
            "INSERT INTO workspaces VALUES ('w','/a','a','old','{}');
             INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at)
             VALUES('s','w','claude-code','Old','manual','/a','idle','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z');",
        )
        .unwrap();
    drop(earlier);
    let mut store = Store::open(file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let mut session = store.agent_session("s").unwrap().unwrap();
    assert_eq!(session.title, "Old");
    for (request, by) in [("r1", None), ("r2", Some("host".to_owned()))] {
        store
            .agent_append(
                &mut session,
                &AgentEvent::PermissionRequested {
                    request_id: request.into(),
                    tool_name: "Bash".into(),
                    title: "rm -rf build".into(),
                    input: json!({"command":"rm -rf build","token":"abc"}),
                    options: vec![],
                },
            )
            .unwrap();
        store
            .agent_append(
                &mut session,
                &AgentEvent::PermissionResolved {
                    request_id: request.into(),
                    decision: Decision::Deny,
                    resolved_by: by,
                },
            )
            .unwrap();
    }
    store.agent_delete("s").unwrap();
    let rows = store
        .audit_query(
            &AuditQuery {
                session_id: Some("s".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap()
        .entries;
    assert_eq!(
        rows.iter()
            .map(|row| (row.actor.as_str(), row.decision.as_str()))
            .collect::<Vec<_>>(),
        [("host", "deny"), ("user", "deny")]
    );
    assert_eq!(rows[1].action, "agent.permission");
    assert_eq!(rows[1].workspace_id.as_deref(), Some("w"));
    assert_eq!(rows[1].detail["tool"], "Bash");
    assert_eq!(
        rows[1].detail["request"],
        json!({"command":"rm -rf build","token":"[redacted]"})
    );
}

#[test]
fn dark_default_migration_keeps_the_appearance_of_profiles_in_use() {
    let upgrade = |seed: &str| {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("state.db");
        let earlier = Connection::open(&file).unwrap();
        earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
        for (version, name, sql) in &MIGRATIONS[..21] {
            earlier.execute_batch(sql).unwrap();
            earlier
                .execute(
                    "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                    params![version, name],
                )
                .unwrap();
        }
        earlier.execute_batch(seed).unwrap();
        drop(earlier);
        let store = Store::open(&file).unwrap();
        (store.get_all("user").unwrap(), temp)
    };
    // In use, never chose a theme: it followed the OS and keeps doing so.
    let (user, _temp) =
        upgrade("INSERT INTO settings VALUES ('user','editor.fontSize','14','old');");
    assert_eq!(user.get("appearance.theme"), Some(&json!("auto")));
    assert_eq!(user.get("editor.fontSize"), Some(&json!(14)));
    let (user, _temp) = upgrade(
        "INSERT INTO workspaces (id,root_path,name,last_opened_at) VALUES ('w','/tmp/w','w','old');",
    );
    assert_eq!(user.get("appearance.theme"), Some(&json!("auto")));
    // A stored choice, 'auto' or another theme, is kept as it is.
    for stored in ["auto", "paper"] {
        let (user, _temp) = upgrade(&format!(
            "INSERT INTO settings VALUES ('user','appearance.theme','\"{stored}\"','old');"
        ));
        assert_eq!(user.get("appearance.theme"), Some(&json!(stored)));
    }
    // Unused profile, and a fresh one: nothing is written, the UI default (dark) applies.
    let (user, _temp) = upgrade("");
    assert!(user.is_empty());
    let temp = tempfile::tempdir().unwrap();
    let fresh = Store::open(temp.path().join("state.db")).unwrap();
    assert!(fresh.get_all("user").unwrap().is_empty());
}

#[test]
fn retention_never_selects_kept_kinds_the_newest_turn_or_unsettled_sessions() {
    use vc_protocol::*;
    let temp = tempfile::tempdir().unwrap();
    let mut store = Store::open(temp.path().join("state.db")).unwrap();
    let workspace = store.upsert_by_root(temp.path()).unwrap();
    let session = |id: &str| AgentSession {
        id: id.into(),
        workspace_id: workspace.id.clone(),
        adapter_id: "claude-code".into(),
        title: "Fixture".into(),
        model: None,
        permission_mode: "default".into(),
        persona_id: None,
        instructions: None,
        cwd: temp.path().display().to_string(),
        vendor_session_id: None,
        status: AgentStatus::Idle,
        created_at: timestamp(),
        updated_at: timestamp(),
        last_seq: 0,
        mission_id: None,
        task_kind: TaskKind::Edit,
        review_of: None,
        arena_id: None,
        handoff_from: None,
        handoff: None,
        effort: None,
        lifecycle: SessionLifecycle::Created,
        environment: None,
        branch: None,
        worktree: None,
        task: None,
        last_error: None,
        archived_events: 0,
    };
    let turn = |text: &str| AgentEvent::UserMessage {
        text: text.into(),
        context: vec![],
        proposed_by: None,
    };
    let thinking = AgentEvent::Thinking {
        message_id: "m".into(),
        text: Some("private".into()),
    };
    let tool = AgentEvent::ToolStarted {
        tool_call_id: "t".into(),
        name: "Bash".into(),
        title: "ls".into(),
        input: json!({}),
    };
    let reply = AgentEvent::AssistantMessage {
        message_id: "m".into(),
        text: "answer".into(),
    };
    let options = AgentEvent::SessionOptions {
        options: AgentSessionOptions {
            resume: true,
            models: vec![],
            permission_modes: vec![],
            capabilities: None,
            efforts: vec![],
            effort: None,
            effort_config_id: None,
            model_config_id: None,
            mode_config_id: None,
        },
    };
    let plan = |content: &str| AgentEvent::PlanUpdated {
        entries: vec![AgentPlanEntry {
            content: content.into(),
            status: AgentPlanStatus::Completed,
            priority: None,
        }],
    };
    let mut events = vec![
        options.clone(),
        plan("older plan"),
        turn("first"),
        thinking.clone(),
        tool.clone(),
        reply.clone(),
        plan("current plan"),
    ];
    events.extend([options, turn("second"), thinking.clone(), tool, reply]);
    let mut stored = Vec::new();
    for id in ["idle", "running", "mission"] {
        let mut row = session(id);
        store.agent_insert(&row).unwrap();
        for event in &events {
            store.agent_append(&mut row, event).unwrap();
        }
        stored.push(row);
    }
    store
        .connection
        .execute_batch(
            "UPDATE agent_events SET ts='2001-01-01T00:00:00.000000000Z';
             UPDATE agent_sessions SET status='running' WHERE id='running';
             INSERT INTO missions (id, workspace_id, title, goal, status, base_ref, base_sha,
               integration_branch, integration_worktree, crew_json, options_json, created_at, updated_at)
               VALUES ('m', (SELECT id FROM workspaces), 't', 'g', 'paused', 'main', 'x', 'b', 'w', '{}', '{}', 'old', 'old');
             UPDATE agent_sessions SET mission_id='m' WHERE id='mission';",
        )
        .unwrap();
    let old = RetentionPolicy {
        before: Some("2020-01-01T00:00:00.000000000Z"),
        max_events: None,
        budget: 1000,
    };
    let found = store.retention_candidates(old).unwrap();
    // seq 1 options and 2 plan (older ones), 4 thinking; the newest turn (from seq 9), the
    // newest options (8) and plan (7), prompts, tool calls (5) and answers stay. Running
    // and open-mission sessions are not touched.
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "idle");
    let seqs: Vec<u64> = found[0].1.iter().map(|event| event.seq).collect();
    assert_eq!(seqs, [1, 2, 4]);
    assert!(found[0].1[2].payload.contains("private"));
    // Nothing is old: neither policy part selects anything.
    let recent = RetentionPolicy {
        before: Some("2000-01-01T00:00:00.000000000Z"),
        ..old
    };
    assert!(store.retention_candidates(recent).unwrap().is_empty());
    // A count limit of 10 removes the oldest two removable events, no more.
    let count = RetentionPolicy {
        before: None,
        max_events: Some(10),
        budget: 1000,
    };
    let found = store.retention_candidates(count).unwrap();
    assert_eq!(
        found[0].1.iter().map(|event| event.seq).collect::<Vec<_>>(),
        [1, 2]
    );
    // The budget bounds one pass.
    let small = RetentionPolicy { budget: 2, ..old };
    assert_eq!(store.retention_candidates(small).unwrap()[0].1.len(), 2);

    // Deleting checks again: a session that started a turn meanwhile keeps its events.
    assert_eq!(store.retention_delete("running", &[1, 2, 4]).unwrap(), 0);
    // Kept kinds and the newest plan are never deleted even if asked.
    assert_eq!(
        store.retention_delete("idle", &[1, 2, 3, 4, 5, 7]).unwrap(),
        3
    );
    let idle = store.agent_session("idle").unwrap().unwrap();
    assert_eq!(idle.archived_events, 3);
    let left: Vec<u64> = store
        .agent_events("idle", None, None, 100)
        .unwrap()
        .iter()
        .map(|entry| entry.seq)
        .collect();
    assert_eq!(left, [3, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(idle.lifecycle, SessionLifecycle::Completed);
    assert!(store.agent_session_options("idle").unwrap().is_some());
    assert!(store.retention_candidates(old).unwrap().is_empty());
    assert_eq!(store.agent_session_ids().unwrap().len(), 3);
    let _ = stored;
}

#[test]
fn event_archive_migration_keeps_v22_sessions_with_nothing_archived() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    for (version, name, sql) in &MIGRATIONS[..22] {
        earlier.execute_batch(sql).unwrap();
        earlier
            .execute(
                "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                params![version, name],
            )
            .unwrap();
    }
    earlier
        .execute_batch(
            "INSERT INTO workspaces (id,root_path,name,last_opened_at) VALUES ('w','/tmp/w','w','old');
             INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at,last_seq)
               VALUES ('old','w','claude-code','Old','default','/tmp/w','idle','old','old',2);
             INSERT INTO agent_events VALUES ('old',1,'old','thinking','{\"type\":\"thinking\",\"messageId\":\"m\",\"text\":null}');",
        )
        .unwrap();
    drop(earlier);
    let store = Store::open(&file).unwrap();
    let old = store.agent_session("old").unwrap().unwrap();
    assert_eq!((old.archived_events, old.last_seq), (0, 2));
    assert_eq!(store.agent_events("old", None, None, 10).unwrap().len(), 1);
}

#[test]
fn migrations_nine_to_twelve_keep_rows_written_at_each_earlier_version() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("state.db");
    let earlier = Connection::open(&file).unwrap();
    earlier.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,applied_at TEXT NOT NULL);").unwrap();
    let apply = |range: std::ops::Range<usize>| {
        for (version, name, sql) in &MIGRATIONS[range] {
            earlier.execute_batch(sql).unwrap();
            earlier
                .execute(
                    "INSERT INTO schema_migrations VALUES(?1,?2,'test')",
                    params![version, name],
                )
                .unwrap();
        }
    };
    // v8: a session and a usage row, which 0009 and 0012 alter.
    apply(0..8);
    earlier
        .execute_batch(
            "INSERT INTO workspaces (id,root_path,name,last_opened_at) VALUES ('w','/tmp/w','w','old');
             INSERT INTO agent_sessions (id,workspace_id,adapter_id,title,permission_mode,cwd,status,created_at,updated_at,last_seq)
               VALUES ('v8','w','claude-code','Written at v8','plan','/tmp/w','idle','old','old',1);
             INSERT INTO agent_events VALUES ('v8',1,'old','thinking','{\"type\":\"thinking\",\"messageId\":\"m\",\"text\":null}');
             INSERT INTO usage_records (ts,workspace_id,session_id,adapter_id,provenance,input_tokens,output_tokens)
               VALUES ('2026-01-01T00:00:00Z','w','v8','ollama','reported',120,30);",
        )
        .unwrap();
    // v9: an arena, before 0010 to 0023.
    apply(8..9);
    earlier
        .execute(
            "INSERT INTO arenas (id,workspace_id,prompt,base_sha,status,created_at) VALUES ('arena','w','Compare','abc','finished','old')",
            [],
        )
        .unwrap();
    // v10: a health run, before 0011 to 0023.
    apply(9..10);
    earlier
        .execute(
            "INSERT INTO health_runs (workspace_id,task_id,label,kind,argv_json,exit_code,duration_ms,output_tail,started_at,trigger) VALUES ('w','test','Tests','test','[\"npm\",\"test\"]',0,42,'ok','old','manual')",
            [],
        )
        .unwrap();
    // v11: a memory item, before 0012 to 0023.
    apply(10..11);
    earlier
        .execute(
            "INSERT INTO project_memory (id,workspace_id,category,title,body,source,created_at,updated_at) VALUES ('m','w','convention','Tabs','Use tabs','user','old','old')",
            [],
        )
        .unwrap();
    drop(earlier);

    let store = Store::open(&file).unwrap();
    assert_eq!(
        check_version(&store.connection).unwrap(),
        MIGRATIONS.last().unwrap().0
    );
    let session = store.agent_session("v8").unwrap().unwrap();
    assert_eq!(
        (session.title.as_str(), session.last_seq),
        ("Written at v8", 1)
    );
    assert!(session.arena_id.is_none() && session.review_of.is_none());
    assert_eq!(store.agent_events("v8", None, None, 10).unwrap().len(), 1);
    let arena = store.arena_get("arena").unwrap().unwrap();
    assert_eq!(
        (arena.arena.prompt.as_str(), arena.arena.status.as_str()),
        ("Compare", "finished")
    );
    let health = store.health_history("w", 10).unwrap();
    assert_eq!(health.len(), 1);
    assert_eq!(
        (health[0].argv.clone(), health[0].duration_ms),
        (vec!["npm".to_string(), "test".to_string()], 42)
    );
    let memory = store.memory_list("w").unwrap();
    assert_eq!(memory.len(), 1);
    assert_eq!(
        (memory[0].title.as_str(), memory[0].body.as_str()),
        ("Tabs", "Use tabs")
    );
    let usage = store
        .usage_summary(vc_protocol::UsageSummaryParams {
            range: vc_protocol::UsageRange::All,
            workspace_id: None,
        })
        .unwrap();
    assert_eq!(usage.totals.turns, 1);
    let shared: (Option<String>, Option<String>) = store
        .connection
        .query_row("SELECT share_id, guest_id FROM usage_records", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(shared, (None, None));
}
