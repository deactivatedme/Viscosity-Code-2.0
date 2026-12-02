use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, LazyLock, Mutex},
};
use tokio::sync::{Semaphore, oneshot};

use serde::Deserialize;
use serde_json::Value;
use vc_protocol::RpcError;

use crate::Host;

pub const MAX_IN_FLIGHT: usize = 64;

#[derive(Deserialize)]
struct Group {
    prefix: String,
    fields: Vec<String>,
    methods: Vec<String>,
}

#[derive(Deserialize)]
struct Rules {
    ordered: Vec<Group>,
    #[cfg(test)]
    unordered: Vec<String>,
    #[cfg(test)]
    #[serde(rename = "maxInFlight")]
    max_in_flight: usize,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../vc-protocol/ordering.json"))
        .unwrap_or_else(|error| panic!("Invalid RPC ordering manifest: {error}"))
});

#[derive(Eq, Hash, PartialEq)]
struct Key {
    group: &'static str,
    values: Vec<String>,
}

fn key(method: &str, params: &Value) -> Option<Key> {
    let group = RULES
        .ordered
        .iter()
        .find(|group| group.methods.iter().any(|name| name == method))?;
    let values = group
        .fields
        .iter()
        .map(|field| params.get(field)?.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    Some(Key {
        group: &group.prefix,
        values,
    })
}

/// One instance per transport connection. Register synchronously at receipt,
/// before starting independent handler tasks. Transports drain accepted jobs.
pub struct ConnectionOrder {
    tail: Mutex<HashMap<Key, oneshot::Receiver<()>>>,
    slots: Arc<Semaphore>,
}

impl Default for ConnectionOrder {
    fn default() -> Self {
        Self {
            tail: Mutex::default(),
            slots: Arc::new(Semaphore::new(MAX_IN_FLIGHT)),
        }
    }
}

impl ConnectionOrder {
    fn schedule_key<F: Future + Send>(
        &self,
        key: Option<Key>,
        job: F,
    ) -> impl Future<Output = F::Output> + Send + use<F> {
        let (previous, done) = if let Some(key) = key {
            let (done, next) = oneshot::channel();
            let mut tail = self
                .tail
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            tail.retain(|_, previous| {
                matches!(
                    previous.try_recv(),
                    Err(oneshot::error::TryRecvError::Empty)
                )
            });
            (tail.insert(key, next), Some(done))
        } else {
            (None, None)
        };
        let slots = self.slots.clone();
        async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let _slot = slots.acquire().await;
            let result = job.await;
            if let Some(done) = done {
                let _ = done.send(());
            }
            result
        }
    }

    pub fn dispatch(
        &self,
        host: Arc<Host>,
        method: String,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + use<> {
        // Derive the key before moving the request into its asynchronous job.
        let ordering_params = key(&method, &params);
        self.schedule_key(ordering_params, async move {
            host.dispatch(&method, params).await
        })
    }

    pub fn dispatch_as(
        &self,
        host: Arc<Host>,
        principal: crate::Principal,
        method: String,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + use<> {
        let ordering_params = key(&method, &params);
        self.schedule_key(ordering_params, async move {
            host.dispatch_as(&principal, &method, params).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use tokio::task::JoinSet;

    #[test]
    fn every_rpc_has_one_classification_including_the_architecture_table() {
        let protocol =
            serde_json::from_str::<Value>(include_str!("../../vc-protocol/methods.json")).unwrap();
        let mut actual = BTreeMap::new();
        for group in &RULES.ordered {
            let mut parts = vec![group.prefix.clone()];
            parts.extend(group.fields.iter().map(|name| format!("{{{name}}}")));
            for method in &group.methods {
                assert!(
                    actual.insert(method.as_str(), parts.join(":")).is_none(),
                    "{method}"
                );
            }
        }
        for method in &RULES.unordered {
            assert!(
                actual.insert(method, "Unordered".into()).is_none(),
                "{method}"
            );
        }
        assert_eq!(RULES.max_in_flight, MAX_IN_FLIGHT);
        let mut expected = protocol["methods"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect::<Vec<_>>();
        expected.sort_unstable();
        assert_eq!(actual.keys().copied().collect::<Vec<_>>(), expected);

        let docs = include_str!("../../../docs/ARCHITECTURE.md")
            .split_once("### RPC ordering")
            .unwrap()
            .1
            .split_once("### Method inventory")
            .unwrap()
            .0;
        let mut documented = BTreeMap::new();
        for row in docs
            .lines()
            .filter(|line| line.starts_with("| `") || line.starts_with("| Unordered ("))
        {
            let mut cells = row.trim_matches('|').split('|').map(str::trim);
            let key = cells.next().unwrap();
            let key = if key.starts_with("Unordered (") {
                "Unordered"
            } else {
                key.trim_matches('`')
            };
            for method in cells
                .next()
                .unwrap()
                .split(", ")
                .map(|name| name.trim_matches('`'))
            {
                assert!(
                    documented.insert(method, key.to_owned()).is_none(),
                    "{method}"
                );
            }
        }
        assert_eq!(documented, actual);
    }

    /// A fetch or push to a remote that does not answer holds only other network calls for
    /// that repository, never staging or committing.
    #[tokio::test]
    async fn a_hanging_fetch_does_not_hold_local_git_writes() {
        let order = ConnectionOrder::default();
        let root = serde_json::json!({"root": "/repo", "remote": "origin"});
        let fetch = order.schedule_key(key("git.fetch", &root), std::future::pending::<()>());
        let fetch = tokio::spawn(fetch);
        tokio::task::yield_now().await;
        for method in ["git.stage", "git.commit", "git.checkout"] {
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                order.schedule_key(key(method, &root), async {}),
            )
            .await
            .unwrap_or_else(|_| panic!("{method} waited for the fetch"));
        }
        // A push to the same repository still waits for the fetch.
        let push = order.schedule_key(key("git.push", &root), async {});
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), push)
                .await
                .is_err()
        );
        fetch.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_ordered_keys_preserve_all_five_thousand_writes_and_interleave() {
        let order = ConnectionOrder::default();
        let applied = Arc::new(Mutex::new(Vec::new()));
        let rendezvous = Arc::new(tokio::sync::Barrier::new(2));
        let mut tasks = JoinSet::new();
        for sequence in 0..5000u32 {
            for pty in ["a", "b"] {
                let applied = applied.clone();
                let rendezvous = rendezvous.clone();
                let key = key("pty.write", &serde_json::json!({"ptyId":pty})).unwrap();
                let job = order.schedule_key(Some(key), async move {
                    if sequence == 0 {
                        rendezvous.wait().await;
                    }
                    let salt = if pty == "a" { 0x6113 } else { 0xf717 };
                    let hash = sequence
                        .wrapping_mul(0x9e37_79b9)
                        .wrapping_add(salt)
                        .rotate_left(13);
                    for _ in 0..hash % 5 {
                        tokio::task::yield_now().await;
                    }
                    if hash.is_multiple_of(79) {
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    }
                    applied.lock().unwrap().push((pty, sequence));
                    if sequence == 0 {
                        // Neither key can log its second write before both log the first.
                        rendezvous.wait().await;
                    }
                });
                tasks.spawn(job);
                if tasks.len() >= MAX_IN_FLIGHT {
                    tokio::time::timeout(std::time::Duration::from_secs(5), tasks.join_next())
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap();
                }
            }
        }
        while let Some(result) = tasks.join_next().await {
            result.unwrap();
        }
        let applied = applied.lock().unwrap();
        for pty in ["a", "b"] {
            assert_eq!(
                applied
                    .iter()
                    .filter_map(|&(id, n)| (pty == id).then_some(n))
                    .collect::<Vec<_>>(),
                (0..5000).collect::<Vec<_>>(),
            );
        }
        assert!(applied[..2].iter().any(|&(id, _)| id == "a"));
        assert!(applied[..2].iter().any(|&(id, _)| id == "b"));
    }
}
