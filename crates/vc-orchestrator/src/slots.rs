//! The host-wide ceiling on processes started by missions and arenas: agent turns and
//! validation commands. Each mission keeps its own `max_parallel` below it. Waiters are
//! served first come, first served, so one mission cannot keep the slots it frees.
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};
use tokio::sync::oneshot;
use vc_store::Store;

/// User setting holding the ceiling.
pub const SETTING: &str = "orchestrator.maxConcurrentProcesses";
pub const DEFAULT: usize = 4;

pub struct Slots {
    state: Mutex<State>,
}

struct State {
    limit: usize,
    used: usize,
    /// Waiters in arrival order; a freed slot goes straight to the first one.
    queue: VecDeque<oneshot::Sender<Slot>>,
}

/// One running process counted against the ceiling; dropping it frees the slot.
pub struct Slot(Arc<Slots>);

impl Slots {
    /// Reads the setting once; `refresh` applies a changed setting.
    pub fn new(store: &Store) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                limit: Self::read(store),
                used: 0,
                queue: VecDeque::new(),
            }),
        })
    }

    fn read(store: &Store) -> usize {
        store
            .get_all("user")
            .ok()
            .and_then(|settings| settings.get(SETTING).and_then(|value| value.as_u64()))
            .map_or(DEFAULT, |value| value.clamp(1, 64) as usize)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn limit(&self) -> usize {
        self.state().limit
    }

    /// Applies the stored setting; a raised limit serves waiting jobs at once.
    pub fn refresh(self: &Arc<Self>, store: &Store) {
        let limit = Self::read(store);
        let mut handed = Vec::new();
        {
            let mut state = self.state();
            state.limit = limit;
            while state.used < state.limit
                && let Some(waiter) = state.queue.pop_front()
            {
                state.used += 1;
                handed.push(waiter);
            }
        }
        // Outside the lock: a waiter that is gone returns its slot, which drops (and hands on).
        for waiter in handed {
            let _ = waiter.send(Slot(self.clone()));
        }
    }

    /// A free slot, unless the host is at its limit or others already wait in line.
    pub fn try_acquire(self: &Arc<Self>) -> Option<Slot> {
        let mut state = self.state();
        state.queue.retain(|waiter| !waiter.is_closed());
        (state.used < state.limit && state.queue.is_empty()).then(|| {
            state.used += 1;
            Slot(self.clone())
        })
    }

    /// Waits in line for a slot.
    pub async fn acquire(self: &Arc<Self>) -> Slot {
        loop {
            let receiver = {
                let mut state = self.state();
                state.queue.retain(|waiter| !waiter.is_closed());
                if state.used < state.limit && state.queue.is_empty() {
                    state.used += 1;
                    return Slot(self.clone());
                }
                let (sender, receiver) = oneshot::channel();
                state.queue.push_back(sender);
                receiver
            };
            if let Ok(slot) = receiver.await {
                return slot;
            }
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let next = {
            let mut state = self.0.state();
            // Still under the limit after this release: the first waiter takes the slot over.
            if state.used <= state.limit
                && let Some(waiter) = state.queue.pop_front()
            {
                Some(waiter)
            } else {
                state.used -= 1;
                None
            }
        };
        // A waiter that is gone hands the slot back, and dropping it here passes it on.
        if let Some(waiter) = next {
            let _ = waiter.send(Slot(self.0.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn the_ceiling_holds_and_waiters_are_served_in_order() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(temp.path().join("state.db")).unwrap();
        store.set("user", SETTING, &serde_json::json!(1)).unwrap();
        let slots = Slots::new(&store);
        let first = slots.try_acquire().unwrap();
        assert!(slots.try_acquire().is_none());
        let (order, mut finished) = tokio::sync::mpsc::unbounded_channel();
        for name in ["a", "b"] {
            let slots = slots.clone();
            let order = order.clone();
            tokio::spawn(async move {
                let slot = slots.acquire().await;
                order.send((name, slot)).unwrap();
            });
            tokio::task::yield_now().await;
        }
        // A free slot never jumps the line.
        drop(first);
        assert!(slots.try_acquire().is_none());
        let (name, slot) = tokio::time::timeout(Duration::from_secs(5), finished.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(name, "a");
        drop(slot);
        let (name, slot) = tokio::time::timeout(Duration::from_secs(5), finished.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(name, "b");
        drop(slot);
        assert!(slots.try_acquire().is_some());
    }

    #[tokio::test]
    async fn a_raised_limit_serves_waiters_and_a_lowered_one_holds_new_starts() {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(temp.path().join("state.db")).unwrap();
        store.set("user", SETTING, &serde_json::json!(1)).unwrap();
        let slots = Slots::new(&store);
        let first = slots.try_acquire().unwrap();
        let waiter = tokio::spawn({
            let slots = slots.clone();
            async move { slots.acquire().await }
        });
        tokio::task::yield_now().await;
        store.set("user", SETTING, &serde_json::json!(2)).unwrap();
        slots.refresh(&store);
        let second = tokio::time::timeout(Duration::from_secs(5), waiter)
            .await
            .unwrap()
            .unwrap();
        store.set("user", SETTING, &serde_json::json!(1)).unwrap();
        slots.refresh(&store);
        drop(first);
        assert!(slots.try_acquire().is_none());
        drop(second);
        assert!(slots.try_acquire().is_some());
    }
}
