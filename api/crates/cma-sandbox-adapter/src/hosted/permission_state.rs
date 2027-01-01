//! Compact permission retention. Reservations cover requested storage, not RSS.

use super::permission_retention_policy::{
    permission_call_bytes, permission_choice_index, permission_finish_allowed, permission_intent_code, permission_is_selected, permission_scope_matches,
    permission_entry_bytes, permission_table_available, permission_table_bytes, PermissionCallShape, PermissionChoice, PermissionIntent,
};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc, OnceLock,
};

use agent_client_protocol_schema::v1::{PermissionOption, PermissionOptionKind};
use cma_sandbox_contract::conversation::PermissionDecision;
use sha2::{Digest as _, Sha256};
use tokio::sync::Semaphore;


pub const MAX_ENTRIES: usize = 128;
pub use cma_runtime_wire::hosted::permission_state::MAX_OPTIONS;
pub use cma_runtime_wire::hosted::permission_state::MAX_OPTION_BYTES;

pub const PROCESS_BYTES: usize = 8 * 1024 * 1024;

/// The caller retains its existing component and aggregate reservation types.
pub trait PermissionRetentionAdmission: Sized {
    type Aggregate;
    type Policy;
    type Answer;
    type Error;

    fn reserve(budget: &Arc<Semaphore>, aggregate: Option<&Self::Aggregate>, bytes: usize)
        -> Result<Self, Self::Error>;
    fn reserve_answer(policy: &Self::Policy, answer: impl FnOnce() -> serde_json::Value)
        -> Result<Self::Answer, Self::Error>;
    fn capacity() -> Self::Error;
    fn invalid() -> Self::Error;
}

pub struct PermissionState<A: PermissionRetentionAdmission> {
    entries: Vec<Arc<Entry<A>>>,
    budget: Arc<Semaphore>,
    aggregate: Option<A::Aggregate>,
    limit: usize,
    scope: [u8; 32],
    active_prompt: bool,
    _table: A,
}

struct Choice {
    id: Box<str>,
    kind: PermissionOptionKind,
}

pub struct Entry<A> {
    scope: [u8; 32],
    id: Box<str>,
    call: serde_json::Value,
    choices: Box<[Choice]>,
    selected: AtomicU8,
    pub owns_prompt_waiter: bool,
    _storage: A,
}

impl<A: PermissionRetentionAdmission> PermissionState<A> {
    // formal: blocked — Retain the single process permission pool. | OnceLock and Tokio Semaphore | Reuse the same original 8 MiB pool and table limit. | hosted::permission_state_binding::tests::isolated_permission_tables_share_the_original_process_pool
    pub fn new(aggregate: Option<A::Aggregate>) -> Result<Self, A::Error> {
        static BUDGET: OnceLock<Arc<Semaphore>> = OnceLock::new();
        Self::with_budget(
            BUDGET
                .get_or_init(|| Arc::new(Semaphore::new(PROCESS_BYTES)))
                .clone(),
            MAX_ENTRIES,
            aggregate,
        )
    }

    // formal: blocked — Reserve the exact table layout before allocating its storage. | Tokio and allocator | Use the checked table size and preserve allocation order. | hosted::permission_state_binding::tests::permission_refusal_and_last_replay_owner_preserve_aggregate_accounting
    fn with_budget(
        budget: Arc<Semaphore>,
        limit: usize,
        aggregate: Option<A::Aggregate>,
    ) -> Result<Self, A::Error> {
        let bytes = permission_table_bytes(size_of::<Self>(), limit, size_of::<Arc<Entry<A>>>())
            .ok_or_else(A::capacity)?;
        let table = A::reserve(&budget, aggregate.as_ref(), bytes)?;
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

    /// Test-only entry point for the original isolated pool fixture.
    // formal: blocked — Use the original explicit fixture budget. | Tokio semaphore and allocator | Forward the same budget and limit to the production admission path. | hosted::permission_state_binding::tests::permission_refusal_and_last_replay_owner_preserve_aggregate_accounting
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_test_budget(
        budget: Arc<Semaphore>,
        limit: usize,
        aggregate: Option<A::Aggregate>,
    ) -> Result<Self, A::Error> {
        Self::with_budget(budget, limit, aggregate)
    }

    // formal: no decision — Observe the original fixture table occupancy.
    #[cfg(any(test, feature = "test-support"))]
    pub fn has_entries(&self) -> bool {
        !self.entries.is_empty()
    }

    // formal: no decision — Borrow the original semaphore already held by the fixture table.
    #[cfg(any(test, feature = "test-support"))]
    pub fn process_pool(&self) -> &Arc<Semaphore> {
        &self.budget
    }

    // formal: blocked — Select only an entry of the current exact prompt scope and request identity. | Arc and iterator | Compare the actual scopes and request IDs with the checked predicate and retain the matching entry. | hosted::permission_state_binding::tests::turn_scope_preserves_uncertain_retries_without_reusing_prior_permission
    pub fn get(&self, id: &str) -> Option<Arc<Entry<A>>> {
        self.entries
            .iter()
            .find(|entry| permission_scope_matches(&entry.scope, &self.scope)
                    && crate::hosted_provider_binding_state::binding_identity_matches(&entry.id, id))
            .cloned()
    }

    // formal: blocked — Begin the supplied original prompt without clearing retained records. | SHA-256 | Compute the original active scope and install it. | hosted::permission_state_binding::tests::turn_scope_preserves_uncertain_retries_without_reusing_prior_permission
    pub fn begin_prompt(&mut self, id: &str) {
        self.scope = prompt_scope(id, true);
        self.active_prompt = true;
    }

    // formal: blocked — Complete only the original active prompt. | Existing prompt scope digest | Compare the actual stored scope and preserve the inactive branch before replacing the original scope. | hosted::permission_state_binding::tests::turn_scope_preserves_uncertain_retries_without_reusing_prior_permission
    pub fn complete_prompt(&mut self, id: &str) {
        let matching = self.active_prompt.then(|| permission_scope_matches(&self.scope, &prompt_scope(id, true)));
        if !permission_finish_allowed(self.active_prompt, matching) {
            return;
        }
        // Keep old records owned, but never apply a prior turn's decision to a
        // reused RPC id. A foreign terminal cannot change an active scope.
        self.scope = prompt_scope(id, false);
        self.active_prompt = false;
    }

    // formal: blocked — Retain the original bounded call, exact identity and complete option roster. | Serde, Wire roster validation and reservation | Reuse the retained match before validation, compute the complete exact charge before cloning and publish only after admission. | hosted::permission_state_binding::tests::permission_refusal_and_last_replay_owner_preserve_aggregate_accounting
    pub fn remember(
        &mut self,
        id: &str,
        call: &serde_json::Value,
        options: &[PermissionOption],
        owns_prompt_waiter: bool,
    ) -> Result<Arc<Entry<A>>, A::Error> {
        if let Some(entry) = self.get(id) {
            return Ok(entry);
        }
        validate::<A>(options)?;
        let shape = match call {
            serde_json::Value::String(value) => PermissionCallShape::Text(value.len()),
            serde_json::Value::Number(_) => PermissionCallShape::Number,
            _ => PermissionCallShape::Other,
        };
        let call_bytes = permission_call_bytes(shape).ok_or_else(A::invalid)?;
        if !crate::hosted_provider_binding_state::native_binding_digest_allowed(id.as_bytes()) {
            return Err(A::invalid());
        }
        if !permission_table_available(self.entries.len(), self.limit) {
            return Err(A::capacity());
        }
        let mut option_bytes = [0; MAX_OPTIONS];
        for (bytes, option) in option_bytes.iter_mut().zip(options) {
            *bytes = option.option_id.0.len();
        }
        let bytes = permission_entry_bytes(
            size_of::<Entry<A>>(),
            id.len(),
            call_bytes,
            size_of::<Choice>(),
            &option_bytes[..options.len()],
        ).ok_or_else(A::capacity)?;
        // Admission precedes all copies retained by the table or an in-flight replay.
        let storage = A::reserve(&self.budget, self.aggregate.as_ref(), bytes)?;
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

// formal: blocked — Compute the original permission scope digest. | SHA-256 | Hash the fixed domain, actual active byte and exact prompt identifier in order. | hosted::permission_state_binding::tests::turn_scope_preserves_uncertain_retries_without_reusing_prior_permission
fn prompt_scope(id: &str, active: bool) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"cma-permission-scope-v1\0");
    hash.update([u8::from(active)]);
    hash.update(id.as_bytes());
    hash.finalize().into()
}

impl<A: PermissionRetentionAdmission> Entry<A> {
    // formal: blocked — Retain only a selected answer and admit its storage before materializing it. | Atomic selection and typed answer reservation | Observe the actual intent and keep the original admission order. | hosted::permission_state_binding::tests::actual_permission_reply_keeps_first_intent_and_preferred_choice
    pub fn admitted_answer(&self, policy: &A::Policy) -> Result<Option<A::Answer>, A::Error> {
        if !permission_is_selected(self.selected.load(Ordering::SeqCst)) {
            return Ok(None);
        }
        A::reserve_answer(policy, || self.answer().expect("selection never resets")).map(Some)
    }

    // formal: blocked — Commit the first original permission intent once. | Atomic compare-and-exchange and typed decision | Project all three actual decisions and preserve the original first-writer rule, even when later choices disagree. | hosted::permission_state_binding::tests::actual_permission_reply_keeps_first_intent_and_preferred_choice
    pub fn select(&self, decision: PermissionDecision) {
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

    // formal: blocked — Return the original selected answer, or cancellation for an unavailable preference. | Atomic intent and ACP choice projection, Serde JSON | Forward the actual option tags to the checked complete priority scan, then preserve the original RPC id and choice. | hosted::permission_state_binding::tests::actual_permission_reply_keeps_first_intent_and_preferred_choice
    pub fn answer(&self) -> Option<serde_json::Value> {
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

// formal: blocked — Validate the complete actual option roster. | ACP schema and borrowed option identifiers | Preserve the original maximum count and exact byte allowance for every option. | hosted::permission_state_binding::tests::oversized_shapes_fail_without_spending_retention_capacity
pub fn validate<A: PermissionRetentionAdmission>(options: &[PermissionOption]) -> Result<(), A::Error> {
    cma_runtime_wire::hosted::permission_state::validate(options).map_err(|_| A::invalid())
}
