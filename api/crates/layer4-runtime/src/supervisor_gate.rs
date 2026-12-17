use std::sync::Arc;

use tokio::sync::{Mutex, OwnedMutexGuard, RwLockReadGuard, RwLockWriteGuard};

use super::{Supervisor, MAX_AGENT_SLOTS};
use crate::mutation_ledger::{Mutation, MutationScope};

/// Scoped execution guard for supervisor mutations.
///
/// Strict lock order across the supervisor:
/// `operation_gate -> slot_gate -> worktree_gate -> spawn_slot_gate -> (agents | browsers | phase | ledger)`.
pub(super) enum OperationGuard<'a> {
    Exclusive(#[allow(dead_code)] RwLockWriteGuard<'a, ()>),
    Slot {
        // Drop the per-slot mutex before releasing the shared operation lock.
        _slot: OwnedMutexGuard<()>,
        _operation: RwLockReadGuard<'a, ()>,
    },
}

impl OperationGuard<'_> {
    pub(super) fn is_shared(&self) -> bool {
        matches!(self, Self::Slot { .. })
    }
}

pub(super) fn concurrent_slot_target(mutation: &Mutation) -> Option<&str> {
    match &mutation.scope {
        MutationScope::AgentSlot { slot, .. }
            if !matches!(
                mutation.action,
                "stop_agent" | "purge_agent_slot" | "prepare_agent_resources"
            ) =>
        {
            Some(slot.as_str())
        }
        _ => None,
    }
}

impl Supervisor {
    pub(super) fn slot_gate(&self, slot: &str) -> Arc<Mutex<()>> {
        let mut gates = self
            .slot_gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if gates.len() >= MAX_AGENT_SLOTS * 4 {
            gates.retain(|_, gate| Arc::strong_count(gate) > 1);
        }
        Arc::clone(
            gates
                .entry(slot.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    }

    pub(super) async fn acquire_operation_gate(&self, mutation: &Mutation) -> OperationGuard<'_> {
        if let Some(slot) = concurrent_slot_target(mutation) {
            let operation = self.operation_gate.read().await;
            let slot = self.slot_gate(slot).lock_owned().await;
            OperationGuard::Slot {
                _slot: slot,
                _operation: operation,
            }
        } else {
            OperationGuard::Exclusive(self.operation_gate.write().await)
        }
    }
}

#[cfg(test)]
#[path = "supervisor_gate_tests.rs"]
mod tests;
