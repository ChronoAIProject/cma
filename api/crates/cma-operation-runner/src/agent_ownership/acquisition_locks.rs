//! Per-agent acquisition serialization with RAII cleanup.
//!
//! Distinct Agents acquire ownership concurrently without blocking one another,
//! while concurrent attempts for the same Agent serialize (or defer under
//! `try_lock`) without duplicating store writes.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use cma_types::AgentId;

#[derive(Default)]
pub struct AgentAcquisitionLocks {
    in_flight: Arc<Mutex<HashMap<AgentId, Weak<AsyncMutex<()>>>>>,
}

pub struct AgentAcquisitionGuard {
    in_flight: Arc<Mutex<HashMap<AgentId, Weak<AsyncMutex<()>>>>>,
    id: AgentId,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for AgentAcquisitionGuard {
    // formal: blocked — Release the Tokio guard before unlinking its unused weak map entry. | one_agent_serializes_without_blocking_another
    fn drop(&mut self) {
        // Release the per-agent mutex and its strong Arc reference first so
        // `strong_count() == 0` accurately detects when no waiter remains.
        drop(self.guard.take());
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if map
            .get(&self.id)
            .is_some_and(|weak| weak.strong_count() == 0)
        {
            map.remove(&self.id);
        }
    }
}

impl AgentAcquisitionLocks {
    // formal: blocked — Take a per-Agent Tokio lock if it is immediately available. | one_agent_serializes_without_blocking_another
    pub fn try_lock(&self, id: &AgentId) -> Option<AgentAcquisitionGuard> {
        let lock = self.entry(id);
        let guard = lock.try_lock_owned().ok()?;
        Some(AgentAcquisitionGuard {
            in_flight: Arc::clone(&self.in_flight),
            id: id.clone(),
            guard: Some(guard),
        })
    }

    // formal: blocked — Wait for the per-Agent Tokio lock and pass its guard to the caller. | one_agent_serializes_without_blocking_another
    pub async fn lock(&self, id: &AgentId) -> AgentAcquisitionGuard {
        let lock = self.entry(id);
        let guard = lock.lock_owned().await;
        AgentAcquisitionGuard {
            in_flight: Arc::clone(&self.in_flight),
            id: id.clone(),
            guard: Some(guard),
        }
    }

    // formal: blocked — Reuse or initialize the live lock in the synchronized weak map. | one_agent_serializes_without_blocking_another
    fn entry(&self, id: &AgentId) -> Arc<AsyncMutex<()>> {
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = map.get(id).and_then(Weak::upgrade) {
            return existing;
        }
        let lock = Arc::new(AsyncMutex::new(()));
        map.insert(id.clone(), Arc::downgrade(&lock));
        lock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_agent_serializes_without_blocking_another() {
        let locks = AgentAcquisitionLocks::default();
        let first = AgentId("first".into());
        let other = AgentId("other".into());
        let held = locks.lock(&first).await;
        assert!(locks.try_lock(&first).is_none());
        let other_guard = locks
            .try_lock(&other)
            .expect("other Agent has its own lock");
        drop(other_guard);
        assert!(!locks.in_flight.lock().unwrap().contains_key(&other));

        let mut queued = std::pin::pin!(locks.lock(&first));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(queued.as_mut(), &mut context).is_pending());
        drop(held);
        let next = queued.await;
        assert!(locks.try_lock(&first).is_none());
        drop(next);
        assert!(locks.in_flight.lock().unwrap().is_empty());
    }
}
