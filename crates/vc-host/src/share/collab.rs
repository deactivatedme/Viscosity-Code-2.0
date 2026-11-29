//! Co-editing for Codeshare (`collab.*`). The host keeps one Yjs document (`yrs`) per
//! shared text file, applies participants' updates, and relays them to everyone else.
//! Saving goes through the normal atomic, conflict-checked write path.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use vc_protocol::*;
use yrs::{
    ClientID, Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, TextRef, Transact,
    Update,
    sync::awareness::{AwarenessUpdate, AwarenessUpdateEntry},
    updates::{decoder::Decode, encoder::Encode},
};

use super::{Active, GuestIdentity};
use crate::{Host, Result, emit, lock};

pub(crate) const COLLAB_UPDATED: &str = "collab.updated";
pub(crate) const COLLAB_AWARENESS: &str = "collab.awareness";
pub(crate) const COLLAB_SAVED: &str = "collab.saved";
pub(crate) const COLLAB_EXTERNAL: &str = "collab.externalChange";

/// Largest file that can be opened collaboratively.
const MAX_FILE: u64 = 8 * 1024 * 1024;
/// Largest single update (base64).
const MAX_UPDATE_B64: usize = 12 * 1024 * 1024;
const MAX_AWARENESS_B64: usize = 16 * 1024;
const OWNER: &str = "owner";
const DISK: &str = "disk";

pub(crate) struct CollabDoc {
    doc: Doc,
    text: TextRef,
    encoding: String,
    has_bom: bool,
    crlf: bool,
    disk_hash: String,
    saved_text: [u8; 32],
    dirty: bool,
    external: bool,
    openers: BTreeSet<String>,
    awareness: BTreeMap<String, HashMap<ClientID, AwarenessUpdateEntry>>,
    watch_id: Option<u64>,
}

fn text_hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn decode_b64(text: &str, limit: usize) -> Result<Vec<u8>> {
    if text.len() > limit {
        return Err(RpcError::too_large("The update is too large"));
    }
    STANDARD
        .decode(text)
        .map_err(|_| RpcError::invalid_params("Invalid base64"))
}

impl CollabDoc {
    fn new(content: &str, encoding: String, has_bom: bool, disk_hash: String) -> Self {
        let doc = Doc::with_options(Options {
            // Offsets match JavaScript strings (Yjs).
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        let text = doc.get_or_insert_text("content");
        let crlf = content.contains("\r\n");
        let normalized = content.replace("\r\n", "\n");
        {
            let mut txn = doc.transact_mut();
            text.insert(&mut txn, 0, &normalized);
        }
        Self {
            doc,
            text,
            encoding,
            has_bom,
            crlf,
            disk_hash,
            saved_text: text_hash(&normalized),
            dirty: false,
            external: false,
            openers: BTreeSet::new(),
            awareness: BTreeMap::new(),
            watch_id: None,
        }
    }

    pub(crate) fn content(&self) -> String {
        self.text.get_string(&self.doc.transact())
    }

    fn refresh_dirty(&mut self) {
        self.dirty = text_hash(&self.content()) != self.saved_text;
    }

    fn opened(&self, path: &str) -> CollabOpened {
        let txn = self.doc.transact();
        CollabOpened {
            path: path.into(),
            state_b64: STANDARD.encode(txn.encode_state_as_update_v1(&StateVector::default())),
            state_vector_b64: STANDARD.encode(txn.state_vector().encode_v1()),
            encoding: self.encoding.clone(),
            has_bom: self.has_bom,
            eol: if self.crlf { "crlf" } else { "lf" }.into(),
            hash: self.disk_hash.clone(),
            dirty: self.dirty,
            external_change: self.external,
            awareness: self
                .awareness
                .iter()
                .filter(|(_, clients)| !clients.is_empty())
                .map(|(origin, clients)| CollabAwarenessState {
                    origin: origin.clone(),
                    state_b64: STANDARD.encode(
                        AwarenessUpdate {
                            clients: clients.clone().into_iter().collect(),
                        }
                        .encode_v1(),
                    ),
                })
                .collect(),
        }
    }

    /// Replaces the text with `next` as a minimal CRDT edit; returns the encoded update.
    fn replace_text(&mut self, next: &str) -> Vec<u8> {
        let current = self.content();
        let a = current.encode_utf16().collect::<Vec<_>>();
        let b = next.encode_utf16().collect::<Vec<_>>();
        let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let suffix = a[prefix..]
            .iter()
            .rev()
            .zip(b[prefix..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        let removed = a.len() - prefix - suffix;
        let inserted = String::from_utf16_lossy(&b[prefix..b.len() - suffix]);
        let mut txn = self.doc.transact_mut();
        let (Ok(start), Ok(removed)) = (u32::try_from(prefix), u32::try_from(removed)) else {
            return Vec::new();
        };
        if removed > 0 {
            self.text.remove_range(&mut txn, start, removed);
        }
        if !inserted.is_empty() {
            self.text.insert(&mut txn, start, &inserted);
        }
        txn.encode_update_v1()
    }

    /// Clears a participant's awareness; returns the removal update for the others.
    fn clear_awareness(&mut self, origin: &str) -> Option<Vec<u8>> {
        let clients = self.awareness.remove(origin)?;
        if clients.is_empty() {
            return None;
        }
        let update = AwarenessUpdate {
            clients: clients
                .into_iter()
                .map(|(client, entry)| {
                    (
                        client,
                        AwarenessUpdateEntry {
                            clock: entry.clock.saturating_add(1),
                            json: Arc::from("null"),
                        },
                    )
                })
                .collect(),
        };
        Some(update.encode_v1())
    }
}

fn origin_of(guest: Option<&GuestIdentity>) -> String {
    guest.map_or_else(|| OWNER.to_owned(), |guest| guest.guest_id.clone())
}

impl Host {
    fn collab_share<T>(
        &self,
        guest: Option<&GuestIdentity>,
        change: impl FnOnce(&mut Active) -> Result<T>,
    ) -> Result<T> {
        let mut state = self.share_state()?;
        let active = state
            .as_mut()
            .filter(|active| guest.is_none_or(|guest| guest.share_id == active.scope.share_id))
            .ok_or_else(|| RpcError::not_found("No share is running"))?;
        change(active)
    }

    /// Canonical path inside the shared root (owner and guests alike).
    fn collab_path(&self, path: &str) -> Result<(String, String, PathBuf)> {
        let resolved = lock(&self.paths)?.resolve(path)?;
        let (share_id, root) = self.collab_share(None, |active| {
            Ok((active.scope.share_id.clone(), active.scope.root.clone()))
        })?;
        if !vc_platform::path_within(&resolved, &root) {
            return Err(RpcError::invalid_params(
                "Only files in the shared folder can be edited together",
            ));
        }
        let key = resolved.to_string_lossy().into_owned();
        Ok((share_id, key, resolved))
    }

    pub(crate) fn collab_open(
        &self,
        guest: Option<&GuestIdentity>,
        params: CollabPath,
    ) -> Result<CollabOpened> {
        let (share_id, key, path) = self.collab_path(&params.path)?;
        let origin = origin_of(guest);
        let existing = self.collab_share(guest, |active| {
            Ok(active.collab.get_mut(&key).map(|doc| {
                doc.openers.insert(origin.clone());
                doc.opened(&key)
            }))
        })?;
        if let Some(opened) = existing {
            return Ok(opened);
        }
        let read = lock(&self.paths)?.read_file(&path, Some(MAX_FILE), None)?;
        let mut doc = CollabDoc::new(&read.content, read.encoding, read.has_bom, read.hash);
        doc.openers.insert(origin.clone());
        let parent = path.parent().map(Path::to_path_buf);
        doc.watch_id = parent.and_then(|dir| lock(&self.watcher).ok()?.watch(&dir, false).ok());
        let (opened, start_listener, stale_watch) = self.collab_share(guest, |active| {
            if active.scope.share_id != share_id {
                return Err(RpcError::not_found("No share is running"));
            }
            // Another participant may have opened it while the file was read.
            if let Some(current) = active.collab.get_mut(&key) {
                current.openers.insert(origin.clone());
                return Ok((current.opened(&key), false, doc.watch_id));
            }
            let opened = doc.opened(&key);
            active.collab.insert(key.clone(), doc);
            let start = !active.collab_listener;
            active.collab_listener = true;
            Ok((opened, start, None))
        })?;
        if let Some(id) = stale_watch {
            let _ = lock(&self.watcher)?.unwatch(id);
        }
        if start_listener && let Some(host) = self.weak.upgrade() {
            spawn_disk_listener(Arc::downgrade(&host), share_id);
        }
        Ok(opened)
    }

    pub(crate) fn collab_update(
        &self,
        guest: Option<&GuestIdentity>,
        params: CollabUpdate,
    ) -> Result<CollabUpdateResult> {
        let bytes = decode_b64(&params.update_b64, MAX_UPDATE_B64)?;
        let update =
            Update::decode_v1(&bytes).map_err(|_| RpcError::invalid_params("Invalid update"))?;
        let (share_id, key, _) = self.collab_path(&params.path)?;
        let dirty = self.collab_share(guest, |active| {
            let doc = active
                .collab
                .get_mut(&key)
                .ok_or_else(|| RpcError::not_found("The document is not open"))?;
            doc.doc
                .transact_mut()
                .apply_update(update)
                .map_err(|error| RpcError::invalid_params(format!("Invalid update: {error}")))?;
            doc.refresh_dirty();
            Ok(doc.dirty)
        })?;
        emit(
            &self.events,
            COLLAB_UPDATED,
            CollabUpdatedEvent {
                share_id,
                path: key,
                update_b64: params.update_b64,
                origin: origin_of(guest),
                dirty,
            },
        );
        Ok(CollabUpdateResult { dirty })
    }

    pub(crate) fn collab_awareness(
        &self,
        guest: Option<&GuestIdentity>,
        params: CollabAwareness,
    ) -> Result<Empty> {
        let bytes = decode_b64(&params.state_b64, MAX_AWARENESS_B64)?;
        let update = AwarenessUpdate::decode_v1(&bytes)
            .map_err(|_| RpcError::invalid_params("Invalid awareness update"))?;
        let (share_id, key, _) = self.collab_path(&params.path)?;
        let origin = origin_of(guest);
        self.collab_share(guest, |active| {
            let doc = active
                .collab
                .get_mut(&key)
                .ok_or_else(|| RpcError::not_found("The document is not open"))?;
            let clients = doc.awareness.entry(origin.clone()).or_default();
            for (client, entry) in update.clients {
                if clients.len() >= 8 && !clients.contains_key(&client) {
                    return Err(RpcError::invalid_params("Too many awareness clients"));
                }
                if &*entry.json == "null" {
                    clients.remove(&client);
                } else {
                    clients.insert(client, entry);
                }
            }
            Ok(())
        })?;
        emit(
            &self.events,
            COLLAB_AWARENESS,
            CollabAwarenessEvent {
                share_id,
                path: key,
                origin,
                state_b64: params.state_b64,
            },
        );
        Ok(Empty {})
    }

    pub(crate) fn collab_save(
        &self,
        guest: Option<&GuestIdentity>,
        params: CollabSave,
    ) -> Result<CollabSaved> {
        let (share_id, key, path) = self.collab_path(&params.path)?;
        let (content, encoding, has_bom, expected) = self.collab_share(guest, |active| {
            let doc = active
                .collab
                .get(&key)
                .ok_or_else(|| RpcError::not_found("The document is not open"))?;
            let text = doc.content();
            let content = if doc.crlf {
                text.replace('\n', "\r\n")
            } else {
                text
            };
            Ok((
                content,
                doc.encoding.clone(),
                doc.has_bom,
                doc.disk_hash.clone(),
            ))
        })?;
        let written = lock(&self.paths)?.write_file(WriteFileParams {
            path: path.to_string_lossy().into_owned(),
            content: content.clone(),
            encoding: Some(encoding),
            has_bom: Some(has_bom),
            expected_hash: Some(expected),
            force: params.force,
        })?;
        let normalized = content.replace("\r\n", "\n");
        self.collab_share(guest, |active| {
            if let Some(doc) = active.collab.get_mut(&key) {
                doc.disk_hash = written.hash.clone();
                doc.saved_text = text_hash(&normalized);
                doc.external = false;
                doc.refresh_dirty();
            }
            Ok(())
        })?;
        emit(
            &self.events,
            COLLAB_SAVED,
            CollabSavedEvent {
                share_id,
                path: key.clone(),
                hash: written.hash.clone(),
                origin: origin_of(guest),
            },
        );
        Ok(CollabSaved {
            path: key,
            hash: written.hash,
        })
    }

    pub(crate) fn collab_close(
        &self,
        guest: Option<&GuestIdentity>,
        params: CollabPath,
    ) -> Result<Empty> {
        let (share_id, key, _) = self.collab_path(&params.path)?;
        let origin = origin_of(guest);
        let (cleared, watch) = self.collab_share(guest, |active| {
            let Some(doc) = active.collab.get_mut(&key) else {
                return Ok((None, None));
            };
            doc.openers.remove(&origin);
            let cleared = doc.clear_awareness(&origin);
            // Unsaved shared edits stay on the host until someone saves or the share ends.
            let watch = if doc.openers.is_empty() && !doc.dirty {
                active.collab.remove(&key).and_then(|doc| doc.watch_id)
            } else {
                None
            };
            Ok((cleared, watch))
        })?;
        if let Some(id) = watch {
            let _ = lock(&self.watcher)?.unwatch(id);
        }
        if let Some(update) = cleared {
            emit_clear(self, &share_id, &key, &origin, &update);
        }
        Ok(Empty {})
    }

    /// A participant left: drop its cursors and selections everywhere.
    pub(crate) fn collab_participant_left(&self, share_id: &str, origin: &str) {
        let Ok(cleared) = self.collab_share(None, |active| {
            if active.scope.share_id != share_id {
                return Ok(Vec::new());
            }
            Ok(active
                .collab
                .iter_mut()
                .filter_map(|(key, doc)| {
                    doc.openers.remove(origin);
                    doc.clear_awareness(origin)
                        .map(|update| (key.clone(), update))
                })
                .collect::<Vec<_>>())
        }) else {
            return;
        };
        for (key, update) in cleared {
            emit_clear(self, share_id, &key, origin, &update);
        }
    }

    /// Releases the file watches of a share's documents.
    pub(crate) fn collab_release(&self, docs: BTreeMap<String, CollabDoc>) {
        if let Ok(mut watcher) = lock(&self.watcher) {
            for doc in docs.into_values() {
                if let Some(id) = doc.watch_id {
                    let _ = watcher.unwatch(id);
                }
            }
        }
    }

    /// A watched file changed on disk: apply it to a clean document, or flag a dirty one.
    fn collab_disk_changed(&self, share_id: &str, path: &Path) {
        let key = path.to_string_lossy().into_owned();
        let Ok(Some(known)) = self.collab_share(None, |active| {
            Ok((active.scope.share_id == share_id)
                .then(|| active.collab.get(&key).map(|doc| doc.disk_hash.clone()))
                .flatten())
        }) else {
            return;
        };
        let Ok(read) =
            lock(&self.paths).and_then(|paths| paths.read_file(path, Some(MAX_FILE), None))
        else {
            return;
        };
        if read.hash == known {
            return;
        }
        let outcome = self.collab_share(None, |active| {
            let Some(doc) = active.collab.get_mut(&key) else {
                return Ok(None);
            };
            if doc.disk_hash == read.hash {
                return Ok(None);
            }
            if doc.dirty {
                doc.external = true;
                return Ok(Some(Err(read.hash.clone())));
            }
            let next = read.content.replace("\r\n", "\n");
            let update = doc.replace_text(&next);
            doc.crlf = read.content.contains("\r\n");
            doc.encoding = read.encoding.clone();
            doc.has_bom = read.has_bom;
            doc.disk_hash = read.hash.clone();
            doc.saved_text = text_hash(&next);
            doc.refresh_dirty();
            Ok(Some(Ok(update)))
        });
        match outcome {
            Ok(Some(Ok(update))) if !update.is_empty() => emit(
                &self.events,
                COLLAB_UPDATED,
                CollabUpdatedEvent {
                    share_id: share_id.into(),
                    path: key,
                    update_b64: STANDARD.encode(update),
                    origin: DISK.into(),
                    dirty: false,
                },
            ),
            Ok(Some(Err(hash))) => emit(
                &self.events,
                COLLAB_EXTERNAL,
                CollabExternalChange {
                    share_id: share_id.into(),
                    path: key,
                    hash,
                },
            ),
            _ => {}
        }
    }
}

fn emit_clear(host: &Host, share_id: &str, path: &str, origin: &str, update: &[u8]) {
    emit(
        &host.events,
        COLLAB_AWARENESS,
        CollabAwarenessEvent {
            share_id: share_id.into(),
            path: path.into(),
            origin: origin.into(),
            state_b64: STANDARD.encode(update),
        },
    );
}

/// Watches host events for changes to open documents until the share ends.
fn spawn_disk_listener(host: Weak<Host>, share_id: String) {
    let Some(strong) = host.upgrade() else {
        return;
    };
    let mut events = strong.subscribe();
    drop(strong);
    tokio::spawn(async move {
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let Some(host) = host.upgrade() else { return };
            if event.event == super::owner::SHARE_ENDED
                && event.payload["shareId"].as_str() == Some(share_id.as_str())
            {
                return;
            }
            if event.event != crate::FS_CHANGED {
                continue;
            }
            let Ok(watches) = host.collab_share(None, |active| {
                Ok((active.scope.share_id == share_id).then(|| {
                    active
                        .collab
                        .values()
                        .filter_map(|doc| doc.watch_id)
                        .collect::<BTreeSet<_>>()
                }))
            }) else {
                return;
            };
            let Some(watches) = watches else { return };
            if !event.payload["watchId"]
                .as_u64()
                .is_some_and(|id| watches.contains(&id))
            {
                continue;
            }
            let paths = event.payload["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|change| change["path"].as_str().map(PathBuf::from))
                .collect::<BTreeSet<_>>();
            let share_id = share_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                for path in paths {
                    host.collab_disk_changed(&share_id, &path);
                }
            })
            .await;
        }
    });
}
