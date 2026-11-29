//! Codeshare co-editing (`collab.*`): convergence, saving, awareness, permissions.

use super::*;
use crate::share_tests::{fixture, guest};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::time::Duration;
use yrs::{
    Doc, GetString, OffsetKind, Options, StateVector, Text, Transact, Update,
    sync::awareness::{AwarenessUpdate, AwarenessUpdateEntry},
    updates::{decoder::Decode, encoder::Encode},
};

/// Deterministic xorshift, so a failing seed can be replayed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

/// A participant's editor: a Yjs document like the UI's.
struct Client {
    who: Principal,
    origin: String,
    doc: Doc,
}

impl Client {
    fn new(who: Principal, origin: &str, state_b64: &str) -> Self {
        let doc = Doc::with_options(Options {
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        doc.transact_mut()
            .apply_update(Update::decode_v1(&STANDARD.decode(state_b64).unwrap()).unwrap())
            .unwrap();
        Self {
            who,
            origin: origin.into(),
            doc,
        }
    }
    fn text(&self) -> String {
        let text = self.doc.get_or_insert_text("content");
        text.get_string(&self.doc.transact())
    }
    /// A random insert or delete; returns the update as base64.
    fn edit(&self, rng: &mut Rng) -> String {
        let text = self.doc.get_or_insert_text("content");
        let mut txn = self.doc.transact_mut();
        let len = text.len(&txn);
        if len > 0 && rng.below(3) == 0 {
            let at = rng.below(u64::from(len)) as u32;
            let count = (1 + rng.below(3) as u32).min(len - at);
            text.remove_range(&mut txn, at, count);
        } else {
            let at = rng.below(u64::from(len) + 1) as u32;
            let words = ["a", "β", "😀", "\n", "fn ", "x\r\ny"];
            let word = words[rng.below(words.len() as u64) as usize];
            text.insert(
                &mut txn,
                at,
                &format!("{}{word}", self.origin.chars().next().unwrap()),
            );
        }
        STANDARD.encode(txn.encode_update_v1())
    }
    fn apply(&self, update_b64: &str) {
        let update = Update::decode_v1(&STANDARD.decode(update_b64).unwrap()).unwrap();
        self.doc.transact_mut().apply_update(update).unwrap();
    }
}

async fn call(host: &Host, who: &Principal, method: &str, params: Value) -> Result<Value> {
    tokio::time::timeout(
        Duration::from_secs(30),
        host.dispatch_as(who, method, params),
    )
    .await
    .unwrap_or_else(|_| panic!("{method} timed out"))
}

fn guest_id(principal: &Principal) -> String {
    match principal {
        Principal::Guest(identity) => identity.guest_id.clone(),
        Principal::Owner => "owner".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_edits_converge_under_random_interleavings() {
    for seed in [1u64, 7, 42, 1234, 99_991] {
        let f = fixture().await;
        let path = f.shared.join("a.txt");
        let owner = Principal::Owner;
        let ada = guest(&f.host, SharePermissions::ALL);
        let bob = guest(&f.host, SharePermissions::ALL);
        let mut events = f.host.subscribe();
        let mut clients = Vec::new();
        for who in [owner, ada, bob] {
            let opened = call(&f.host, &who, "collab.open", json!({ "path": path }))
                .await
                .unwrap();
            assert_eq!(opened["eol"], "lf");
            let origin = guest_id(&who);
            clients.push(Client::new(
                who,
                &origin,
                opened["stateB64"].as_str().unwrap(),
            ));
        }
        let mut rng = Rng(seed);
        // Each client edits locally, sends its updates in order; broadcasts arrive late
        // and in random order across documents.
        let mut inbox: Vec<Vec<String>> = vec![Vec::new(); clients.len()];
        for _ in 0..120 {
            let index = rng.below(clients.len() as u64) as usize;
            let update = clients[index].edit(&mut rng);
            call(
                &f.host,
                &clients[index].who,
                "collab.update",
                json!({ "path": path, "updateB64": update }),
            )
            .await
            .unwrap();
            while let Ok(event) = events.try_recv() {
                if event.event == "collab.updated" {
                    let origin = event.payload["origin"].as_str().unwrap();
                    for (target, client) in clients.iter().enumerate() {
                        if client.origin != origin {
                            inbox[target].push(event.payload["updateB64"].as_str().unwrap().into());
                        }
                    }
                }
            }
            // Deliver a random subset of pending updates, shuffled.
            for target in 0..clients.len() {
                let pending = &mut inbox[target];
                let deliver = rng.below(pending.len() as u64 + 1) as usize;
                for _ in 0..deliver {
                    let pick = rng.below(pending.len() as u64) as usize;
                    let update = pending.swap_remove(pick);
                    clients[target].apply(&update);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        while let Ok(event) = events.try_recv() {
            if event.event == "collab.updated" {
                let origin = event.payload["origin"].as_str().unwrap();
                for (target, client) in clients.iter().enumerate() {
                    if client.origin != origin {
                        inbox[target].push(event.payload["updateB64"].as_str().unwrap().into());
                    }
                }
            }
        }
        for (target, pending) in inbox.into_iter().enumerate() {
            for update in pending.into_iter().rev() {
                clients[target].apply(&update);
            }
        }
        let expected = {
            let state = f.host.share_state().unwrap();
            state.as_ref().unwrap().collab[path.to_str().unwrap()].content()
        };
        assert!(expected.chars().count() > 20, "seed {seed}: {expected:?}");
        for client in &clients {
            assert_eq!(client.text(), expected, "seed {seed}: {}", client.origin);
        }
        let opened = call(
            &f.host,
            &Principal::Owner,
            "collab.open",
            json!({ "path": path }),
        )
        .await
        .unwrap();
        assert_eq!(opened["dirty"], true);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn save_writes_the_converged_text_with_the_original_encoding_and_line_endings() {
    let f = fixture().await;
    let cases: [(&str, Vec<u8>, &str); 3] = [
        (
            "crlf-bom.txt",
            b"\xef\xbb\xbfone\r\ntwo\r\n".to_vec(),
            "utf-8",
        ),
        ("latin.txt", b"caf\xe9\nna\xefve\n".to_vec(), "windows-1252"),
        (
            "utf16.txt",
            [0xff, 0xfe]
                .into_iter()
                .chain("ä\r\nb".encode_utf16().flat_map(u16::to_le_bytes))
                .collect(),
            "utf-16le",
        ),
    ];
    let ada = guest(&f.host, SharePermissions::ALL);
    let mut events = f.host.subscribe();
    for (name, bytes, encoding) in cases {
        let path = f.shared.join(name);
        std::fs::write(&path, &bytes).unwrap();
        let owner_open = call(
            &f.host,
            &Principal::Owner,
            "collab.open",
            json!({ "path": path }),
        )
        .await
        .unwrap();
        assert_eq!(owner_open["encoding"], encoding, "{name}");
        let guest_open = call(&f.host, &ada, "collab.open", json!({ "path": path }))
            .await
            .unwrap();
        let owner = Client::new(
            Principal::Owner,
            "owner",
            owner_open["stateB64"].as_str().unwrap(),
        );
        let other = Client::new(ada.clone(), "g", guest_open["stateB64"].as_str().unwrap());
        assert!(!owner.text().contains('\r'), "{name}: text is kept with LF");
        // Both edit at once, at different positions.
        let first = {
            let text = owner.doc.get_or_insert_text("content");
            let mut txn = owner.doc.transact_mut();
            text.insert(&mut txn, 0, "é-");
            STANDARD.encode(txn.encode_update_v1())
        };
        let second = {
            let text = other.doc.get_or_insert_text("content");
            let mut txn = other.doc.transact_mut();
            let end = text.len(&txn);
            text.insert(&mut txn, end, "\n-end");
            STANDARD.encode(txn.encode_update_v1())
        };
        for (who, update) in [(&Principal::Owner, &first), (&ada, &second)] {
            call(
                &f.host,
                who,
                "collab.update",
                json!({ "path": path, "updateB64": update }),
            )
            .await
            .unwrap();
        }
        owner.apply(&second);
        other.apply(&first);
        assert_eq!(owner.text(), other.text());
        let saved = call(&f.host, &ada, "collab.save", json!({ "path": path }))
            .await
            .unwrap();
        let disk = std::fs::read(&path).unwrap();
        let (content, detected, bom) = vc_fs_decode(&disk, encoding);
        assert_eq!(detected, encoding, "{name}");
        let expected_eol = if bytes.windows(2).any(|w| w == b"\r\n") || name == "utf16.txt" {
            owner.text().replace('\n', "\r\n")
        } else {
            owner.text()
        };
        assert_eq!(content, expected_eol, "{name}");
        assert_eq!(bom, name != "latin.txt", "{name}");
        let event = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let event = events.recv().await.unwrap();
                if event.event == "collab.saved" && event.payload["path"] == json!(path) {
                    return event.payload;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(event["hash"], saved["hash"]);
        assert_eq!(event["origin"], json!(guest_id(&ada)));
        let reopened = call(
            &f.host,
            &Principal::Owner,
            "collab.open",
            json!({ "path": path }),
        )
        .await
        .unwrap();
        assert_eq!(reopened["dirty"], false);
    }
}

fn vc_fs_decode(bytes: &[u8], encoding: &str) -> (String, String, bool) {
    let mut policy = vc_fs::PathPolicy::default();
    let dir = tempfile::tempdir().unwrap();
    let root = vc_platform::canonicalize(dir.path()).unwrap();
    policy.add_root(&root).unwrap();
    std::fs::write(root.join("f"), bytes).unwrap();
    let read = policy
        .read_file(&root.join("f"), None, Some(encoding))
        .unwrap();
    (read.content, read.encoding, read.has_bom)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn awareness_is_relayed_and_cleared_when_a_guest_disconnects() {
    let f = fixture().await;
    let path = f.shared.join("a.txt");
    let (identity, _) = f
        .host
        .admit_guest("Grace".into(), "fp".into(), Some(SharePermissions::ALL))
        .unwrap();
    let grace = Principal::Guest(identity.clone());
    call(&f.host, &grace, "collab.open", json!({ "path": path }))
        .await
        .unwrap();
    let mut events = f.host.subscribe();
    let state = AwarenessUpdate {
        clients: [(
            yrs::ClientID::new(77),
            AwarenessUpdateEntry {
                clock: 3,
                json: r#"{"user":{"name":"Grace","colour":2},"cursor":{"anchor":1,"head":4}}"#
                    .into(),
            },
        )]
        .into_iter()
        .collect(),
    };
    call(
        &f.host,
        &grace,
        "collab.awareness",
        json!({ "path": path, "stateB64": STANDARD.encode(state.encode_v1()) }),
    )
    .await
    .unwrap();
    let relayed = events.recv().await.unwrap();
    assert_eq!(relayed.event, "collab.awareness");
    assert_eq!(relayed.payload["origin"], json!(identity.guest_id));
    // A participant opening later receives the current states.
    let opened = call(
        &f.host,
        &Principal::Owner,
        "collab.open",
        json!({ "path": path }),
    )
    .await
    .unwrap();
    assert_eq!(opened["awareness"].as_array().unwrap().len(), 1);
    f.host.guest_disconnected(&identity);
    let cleared = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.event == "collab.awareness" {
                return event.payload;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(cleared["origin"], json!(identity.guest_id));
    let update = AwarenessUpdate::decode_v1(
        &STANDARD
            .decode(cleared["stateB64"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    let entry = &update.clients[&yrs::ClientID::new(77)];
    assert_eq!(&*entry.json, "null");
    assert_eq!(entry.clock, 4);
    let opened = call(
        &f.host,
        &Principal::Owner,
        "collab.open",
        json!({ "path": path }),
    )
    .await
    .unwrap();
    assert_eq!(opened["awareness"], json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guest_without_edit_cannot_update_or_save_and_hidden_files_cannot_be_opened() {
    let f = fixture().await;
    let path = f.shared.join("a.txt");
    std::fs::write(f.shared.join(".env"), "TOKEN=x\n").unwrap();
    let reader = guest(&f.host, SharePermissions::default());
    let opened = call(&f.host, &reader, "collab.open", json!({ "path": path }))
        .await
        .unwrap();
    let client = Client::new(reader.clone(), "r", opened["stateB64"].as_str().unwrap());
    let update = client.edit(&mut Rng(5));
    for (method, params) in [
        (
            "collab.update",
            json!({ "path": path, "updateB64": update }),
        ),
        ("collab.save", json!({ "path": path })),
    ] {
        let error = call(&f.host, &reader, method, params).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied, "{method}");
        assert_eq!(error.details.unwrap()["permission"], "edit");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "shared\n");
    let content =
        f.host.share_state().unwrap().as_ref().unwrap().collab[path.to_str().unwrap()].content();
    assert_eq!(content, "shared\n");
    for who in [reader.clone(), guest(&f.host, SharePermissions::ALL)] {
        let error = call(
            &f.host,
            &who,
            "collab.open",
            json!({ "path": f.shared.join(".env") }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        let error = call(
            &f.host,
            &who,
            "collab.open",
            json!({ "path": f.other.join("b.txt") }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::PermissionDenied);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disk_changes_apply_to_clean_documents_and_flag_dirty_ones() {
    let f = fixture().await;
    let path = f.shared.join("a.txt");
    let opened = call(
        &f.host,
        &Principal::Owner,
        "collab.open",
        json!({ "path": path }),
    )
    .await
    .unwrap();
    let client = Client::new(
        Principal::Owner,
        "owner",
        opened["stateB64"].as_str().unwrap(),
    );
    let mut events = f.host.subscribe();
    tokio::time::sleep(Duration::from_millis(200)).await;
    std::fs::write(&path, "shared\nfrom disk\n").unwrap();
    let applied = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.event == "collab.updated" && event.payload["origin"] == "disk" {
                return event.payload;
            }
        }
    })
    .await
    .expect("disk change applied as an update");
    client.apply(applied["updateB64"].as_str().unwrap());
    assert_eq!(client.text(), "shared\nfrom disk\n");
    // With unsaved shared edits, a disk change is flagged instead.
    let update = {
        let text = client.doc.get_or_insert_text("content");
        let mut txn = client.doc.transact_mut();
        text.insert(&mut txn, 0, "unsaved ");
        STANDARD.encode(txn.encode_update_v1())
    };
    call(
        &f.host,
        &Principal::Owner,
        "collab.update",
        json!({ "path": path, "updateB64": update }),
    )
    .await
    .unwrap();
    std::fs::write(&path, "someone else\n").unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.event == "collab.externalChange" {
                return;
            }
        }
    })
    .await
    .expect("external change flagged");
    let error = call(
        &f.host,
        &Principal::Owner,
        "collab.save",
        json!({ "path": path }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone else\n");
    call(
        &f.host,
        &Principal::Owner,
        "collab.save",
        json!({ "path": path, "force": true }),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "unsaved shared\nfrom disk\n"
    );
    let _ = StateVector::default();
}
