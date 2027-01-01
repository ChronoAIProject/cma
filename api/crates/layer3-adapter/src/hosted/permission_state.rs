//! Compact permission retention. Reservations cover requested storage, not RSS.

use crate::ingress_budget::diagnostic::text;
use cma_sandbox_adapter::hosted_permission_retention_policy::{
    permission_choice_index, permission_finish_allowed, permission_intent_code, permission_is_selected,
    permission_table_available, PermissionChoice, PermissionIntent,
};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc, OnceLock,
};

use crate::ingress_budget::{IngressBudget, IngressReservation};
use sha2::{Digest as _, Sha256};
use tokio::sync::Semaphore;

use crate::{AdapterError, PermissionDecision, PermissionOption, PermissionOptionKind, Result};

pub(super) const MAX_ENTRIES: usize = 128;
#[cfg(test)]
use cma_runtime_wire::hosted::permission_state::MAX_OPTIONS;
pub(super) use cma_runtime_wire::hosted::permission_state::MAX_OPTION_BYTES;

const PROCESS_BYTES: usize = 8 * 1024 * 1024;
// Conservative padding for Arc/control/alignment, separate from allocator RSS.
const LAYOUT_ALLOWANCE: usize = 128;

pub(super) struct PermissionState {
    entries: Vec<Arc<Entry>>,
    budget: Arc<Semaphore>,
    aggregate: Option<IngressBudget>,
    limit: usize,
    scope: [u8; 32],
    active_prompt: bool,
    _table: IngressReservation,
}

struct Choice {
    id: Box<str>,
    kind: PermissionOptionKind,
}

pub(super) struct Entry {
    scope: [u8; 32],
    id: Box<str>,
    call: serde_json::Value,
    choices: Box<[Choice]>,
    selected: AtomicU8,
    pub(super) owns_prompt_waiter: bool,
    _storage: IngressReservation,
}

impl PermissionState {
    pub(super) fn new(aggregate: Option<IngressBudget>) -> Result<Self> {
        static BUDGET: OnceLock<Arc<Semaphore>> = OnceLock::new();
        Self::with_budget(
            BUDGET
                .get_or_init(|| Arc::new(Semaphore::new(PROCESS_BYTES)))
                .clone(),
            MAX_ENTRIES,
            aggregate,
        )
    }

    fn with_budget(
        budget: Arc<Semaphore>,
        limit: usize,
        aggregate: Option<IngressBudget>,
    ) -> Result<Self> {
        let bytes = size_of::<Self>() + LAYOUT_ALLOWANCE + limit * size_of::<Arc<Entry>>();
        let table = reserve(&budget, aggregate.as_ref(), bytes)?;
        Ok(Self {
            entries: Vec::with_capacity(limit),
            budget,
            aggregate,
            limit,
            scope: [0; 32],
            active_prompt: false,
            _table: table,
        })
    }

    pub(super) fn get(&self, id: &str) -> Option<Arc<Entry>> {
        self.entries
            .iter()
            .find(|entry| entry.scope == self.scope && &*entry.id == id)
            .cloned()
    }

    pub(super) fn begin_prompt(&mut self, id: &str) {
        self.scope = prompt_scope(id, true);
        self.active_prompt = true;
    }

    // formal: blocked — Complete only the original active prompt. | Existing prompt scope digest | Compare the actual stored scope and preserve the inactive branch before replacing the original scope. | hosted::permission_state::tests::turn_scope_preserves_uncertain_retries_without_reusing_prior_permission
    pub(super) fn complete_prompt(&mut self, id: &str) {
        let matching = self.active_prompt.then(|| self.scope == prompt_scope(id, true));
        if !permission_finish_allowed(self.active_prompt, matching) {
            return;
        }
        // Keep old records owned, but never apply a prior turn's decision to a
        // reused RPC id. A foreign terminal cannot change an active scope.
        self.scope = prompt_scope(id, false);
        self.active_prompt = false;
    }

    pub(super) fn remember(
        &mut self,
        id: &str,
        call: &serde_json::Value,
        options: &[PermissionOption],
        owns_prompt_waiter: bool,
    ) -> Result<Arc<Entry>> {
        if let Some(entry) = self.get(id) {
            return Ok(entry);
        }
        validate(options)?;
        let call_bytes = match call {
            serde_json::Value::String(value) if value.len() <= 256 => value.len(),
            serde_json::Value::Number(_) => 256,
            _ => return Err(invalid()),
        };
        if !cma_sandbox_adapter::hosted_provider_binding_state::native_binding_digest_allowed(id.as_bytes()) {
            return Err(invalid());
        }
        if !permission_table_available(self.entries.len(), self.limit) {
            return Err(capacity());
        }
        let bytes = size_of::<Entry>()
            + LAYOUT_ALLOWANCE
            + id.len()
            + call_bytes
            + options.len() * size_of::<Choice>()
            + options
                .iter()
                .map(|option| option.option_id.0.len())
                .sum::<usize>();
        // Admission precedes all copies retained by the table or an in-flight replay.
        let storage = reserve(&self.budget, self.aggregate.as_ref(), bytes)?;
        let mut choices = Vec::with_capacity(options.len());
        for option in options {
            choices.push(Choice {
                id: option.option_id.0.as_ref().into(),
                kind: option.kind,
            });
        }
        let entry = Arc::new(Entry {
            scope: self.scope,
            id: id.into(),
            call: call.clone(),
            choices: choices.into_boxed_slice(),
            selected: AtomicU8::new(0),
            owns_prompt_waiter,
            _storage: storage,
        });
        self.entries.push(entry.clone());
        Ok(entry)
    }
}

fn prompt_scope(id: &str, active: bool) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"cma-permission-scope-v1\0");
    hash.update([u8::from(active)]);
    hash.update(id.as_bytes());
    hash.finalize().into()
}

impl Entry {
    pub(super) fn admitted_answer(
        &self,
        policy: &crate::ingress_budget::IngressOwnershipPolicy,
    ) -> Result<Option<crate::ingress_budget::SharedOwned<serde_json::Value>>> {
        if !permission_is_selected(self.selected.load(Ordering::SeqCst)) {
            return Ok(None);
        }
        let storage =
            policy.reserve(crate::ingress_budget::IngressClass::Control, reply_plan()?)?;
        Ok(Some(storage.initialize(|| {
            self.answer().expect("selection never resets")
        })))
    }

    // formal: blocked — Commit the first original permission intent once. | Atomic compare-and-exchange and typed decision | Project all three actual decisions and preserve the original first-writer rule, even when later choices disagree. | hosted::permission_state::tests::actual_permission_reply_keeps_first_intent_and_preferred_choice
    pub(super) fn select(&self, decision: PermissionDecision) {
        let intent = match decision {
            PermissionDecision::Allow => PermissionIntent::Allow,
            PermissionDecision::Deny => PermissionIntent::Deny,
            PermissionDecision::Abort => PermissionIntent::Abort,
        };
        let value = permission_intent_code(intent);
        // The first durable intent wins even if its write is cancelled or uncertain.
        let _ = self
            .selected
            .compare_exchange(0, value, Ordering::SeqCst, Ordering::SeqCst);
    }

    // formal: blocked — Return the original selected answer, or cancellation for an unavailable preference. | Atomic intent and ACP choice projection, Serde JSON | Forward the actual option tags to the checked complete priority scan, then preserve the original RPC id and choice. | hosted::permission_state::tests::actual_permission_reply_keeps_first_intent_and_preferred_choice
    pub(super) fn answer(&self) -> Option<serde_json::Value> {
        let selected = self.selected.load(Ordering::SeqCst);
        if !permission_is_selected(selected) {
            return None;
        }
        let mut observed = [PermissionChoice::Other; cma_runtime_wire::hosted::permission_state::MAX_OPTIONS];
        for (kind, choice) in observed.iter_mut().zip(self.choices.iter()) {
            *kind = match choice.kind {
                PermissionOptionKind::AllowOnce => PermissionChoice::AllowOnce,
                PermissionOptionKind::AllowAlways => PermissionChoice::AllowAlways,
                PermissionOptionKind::RejectOnce => PermissionChoice::RejectOnce,
                PermissionOptionKind::RejectAlways => PermissionChoice::RejectAlways,
                _ => PermissionChoice::Other,
            };
        }
        let choice = permission_choice_index(selected, &observed[..self.choices.len()])
            .map(|index| &self.choices[index]);
        let outcome = match choice {
            Some(choice) => serde_json::json!({"outcome":"selected", "optionId": &*choice.id}),
            None => serde_json::json!({"outcome":"cancelled"}),
        };
        Some(serde_json::json!({"jsonrpc":"2.0", "id":self.call, "result":{"outcome":outcome}}))
    }
}

pub(super) fn reply_plan() -> Result<crate::ingress_budget::AllocationPlan> {
    // Selected answers use six map entries across three objects. Charge a
    // complete BTree node per entry (eleven pairs, header and twelve edges),
    // both bounded variable strings, and all fixed keys/literals (under 256).
    let node = 11 * size_of::<(String, serde_json::Value)>() + 14 * size_of::<usize>();
    crate::ingress_budget::AllocationPlan::new(
        "permission control reply",
        &[
            6 * node,
            256,
            MAX_OPTION_BYTES,
            256,
            crate::ingress_budget::sizing::shared_owner_bytes::<serde_json::Value>(),
        ],
    )
}

// formal: blocked — Validate the complete actual option roster. | ACP schema and borrowed option identifiers | Preserve the original maximum count and exact byte allowance for every option. | hosted::permission_state::tests::oversized_shapes_fail_without_spending_retention_capacity
pub(super) fn validate(options: &[PermissionOption]) -> Result<()> {
    cma_runtime_wire::hosted::permission_state::validate(options).map_err(|_| invalid())
}

fn reserve(
    budget: &Arc<Semaphore>,
    aggregate: Option<&IngressBudget>,
    bytes: usize,
) -> Result<IngressReservation> {
    IngressReservation::try_acquire(budget, aggregate, bytes).ok_or_else(capacity)
}

fn capacity() -> AdapterError {
    AdapterError::Unavailable(text("runtime permission retention capacity exhausted"))
}

fn invalid() -> AdapterError {
    AdapterError::Rejected(text(
        "runtime permission retention shape exceeds its bounds",
    ))
}

#[cfg(test)]
#[path = "permission_state_tests.rs"]
mod tests;
