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
    assert_eq!(daily[2].per_adapter[0].tokens, 18);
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
    assert_eq!(check_version(&store.connection).unwrap(), 14);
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
