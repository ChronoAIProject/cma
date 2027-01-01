//! Bind the retained mutation ledger to the original in-memory backend.
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_authority_binding {
    () => {
use std::collections::{BTreeMap, VecDeque};

use serde::{de::DeserializeOwned, Serialize};

use super::{mutations::MutationPayload, state, InMemoryHostedBackend, MemoryRuntime};
use cma_sandbox_adapter::memory_authority_policy::{
    memory_action_binds_receiver, memory_cached_replay_key_matches, memory_mutation_fence_valid,
    memory_mutation_followup, memory_mutation_preflight_refusal,
    memory_mutation_receipt_limit_exceeded, memory_replayed_agent_fence,
    memory_workspace_descendant_access,
    memory_target_superseded, MemoryMutationFollowup,
    memory_origin_after_horizon, memory_replay_parent_current,
    memory_same_receiver, memory_successor_receiver, prepared_slot_verification, memory_workspace_scope,
    PreparedSlotVerification, MemoryMutationKey, MemoryMutationPreflightRefusal,
    MemoryMutationScope, MemoryReceiver,
    PreparedSlotAuthorityRefusal, PreparedSlotOpen,
};
use crate::wire::v4::RuntimeIdentity;
use crate::wire::{FencedReceipt, FencedRequest};
use crate::{AdapterError, AgentSlot, RuntimeHandle};

#[cfg(test)]
const RECEIPTS_PER_SCOPE: usize = 256;

/// Runtime, workspace lineage, agent slot and active credential delivery have
/// independent fence sequences. Credential delivery follows custody generations.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MutationScope {
    Runtime,
    Workspace(String),
    Agent { workspace: String, slot: AgentSlot },
    Credential,
}

impl MutationScope {
    // formal: no decision — Borrow the existing discriminant and scope labels.
    fn identity(&self) -> MemoryMutationScope<'_> {
        match self {
            Self::Runtime => MemoryMutationScope::Runtime,
            Self::Workspace(workspace) => MemoryMutationScope::Workspace(workspace),
            Self::Agent { workspace, slot } => MemoryMutationScope::Agent(workspace, &slot.0),
            Self::Credential => MemoryMutationScope::Credential,
        }
    }

    // formal: no decision — Copy the original slot and the verified parent scope into the existing mutation type.
    pub(super) fn agent<P>(request: &FencedRequest<P>, slot: &AgentSlot) -> crate::Result<Self> {
        Ok(Self::Agent {
            workspace: workspace_scope(request)?.to_owned(),
            slot: slot.clone(),
        })
    }
}

// formal: core — Select the exact parent Workspace from the actual mutation provenance. | hosted::memory_authority_policy::memory_workspace_scope
pub(super) fn workspace_scope<P>(request: &FencedRequest<P>) -> crate::Result<&str> {
    let workspace = request.provenance.as_ref().and_then(|provenance| provenance.workspace_id.as_deref());
    memory_workspace_scope(workspace)
        .ok_or_else(|| AdapterError::Rejected("slot mutation requires a parent workspace".into()))
}

#[derive(Debug, Clone, Default)]
pub(super) struct MutationLedger {
    scopes: BTreeMap<MutationScope, ScopeLedger>,
    receipts: BTreeMap<String, MutationReceipt>,
}

#[derive(Debug, Clone, Default)]
struct ScopeLedger {
    current_fence: u64,
    descendants_blocked: bool,
    admissions: u64,
    descendant_barrier: u64,
    origins: BTreeMap<&'static str, u64>,
    completion_order: VecDeque<String>,
}

#[derive(Debug, Clone)]
struct MutationReceipt {
    scope: MutationScope,
    action: &'static str,
    originating_fence: u64,
    fingerprint: String,
    admission_rank: u64,
    parent_barrier: u64,
    receiver: Option<RuntimeIdentity>,
    result: crate::Result<serde_json::Value>,
}

struct Admission<'a> {
    scope: MutationScope,
    action: &'static str,
    rt_op_id: &'a str,
    authority_fence: u64,
    originating_fence: u64,
    receiver: Option<RuntimeIdentity>,
    parent_superseded: bool,
}

// formal: no decision — Borrow the four original receiver fields.
fn receiver_fields(identity: &RuntimeIdentity) -> MemoryReceiver<'_> {
    MemoryReceiver {
        sandbox: &identity.sandbox_id,
        generation: identity.generation,
        home: &identity.home_identity,
        boot: &identity.boot_id,
    }
}

impl MutationLedger {
    /// Read-only preparation lease check for one unowned prepared Agent slot.
    // formal: core — Check the original three fence scopes, then the actual latest prepared open and receiver. | hosted::memory_authority_policy::prepared_slot_verification
    pub(super) fn verify_prepared_slot_authority(
        &self,
        workspace: &str,
        slot: &AgentSlot,
        open_rt_op_id: &str,
        receiver: &RuntimeIdentity,
        authority_fence: u64,
    ) -> crate::Result<()> {
        let workspace_scope = MutationScope::Workspace(workspace.to_owned());
        let slot_scope = MutationScope::Agent {
            workspace: workspace.to_owned(),
            slot: slot.clone(),
        };
        let parent = self.scopes.get(&workspace_scope);
        let fence = |ledger: Option<&ScopeLedger>| ledger.map_or(0, |ledger| ledger.current_fence);
        let verification = prepared_slot_verification(
            authority_fence,
            fence(self.scopes.get(&MutationScope::Runtime)),
            fence(parent),
            fence(self.scopes.get(&slot_scope)),
            parent.is_some_and(|ledger| ledger.descendants_blocked),
            || {
                let parent_barrier = parent.map_or(0, |ledger| ledger.descendant_barrier);
                let receipt = self.receipts.get(open_rt_op_id)?;
                let latest = self
                    .scopes
                    .get(&slot_scope)
                    .and_then(|ledger| ledger.completion_order.back())
                    .map(String::as_str);
                let retained_binding = match &receipt.scope {
                    MutationScope::Agent { workspace, slot } => Some((workspace.as_str(), slot.0.as_str())),
                    _ => None,
                };
                Some(PreparedSlotOpen {
                    workspace,
                    slot: &slot.0,
                    retained_binding,
                    action: receipt.action,
                    retained_barrier: receipt.parent_barrier,
                    current_barrier: parent_barrier,
                    retained_receiver: receipt.receiver.as_ref().map(receiver_fields),
                    receiver: receiver_fields(receiver),
                    succeeded: receipt.result.is_ok(),
                    latest_operation: latest,
                    operation: open_rt_op_id,
                })
            },
        );
        let detail = match verification {
            PreparedSlotVerification::Accepted => return Ok(()),
            PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::InvalidFence) =>
                "prepared_agent_stale_fence: preparation lease fence is invalid",
            PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::StaleFence) =>
                "prepared_agent_stale_fence: preparation lease fence is stale",
            PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::WorkspaceSuperseded) =>
                "prepared_agent_unavailable: prepared workspace was superseded",
            PreparedSlotVerification::MissingReceipt =>
                "prepared_agent_unavailable: prepared open operation is absent",
            PreparedSlotVerification::ReceiptMismatch =>
                "prepared_agent_unavailable: prepared open receipt does not match this slot",
        };
        Err(AdapterError::Rejected(detail.into()))
    }

    /// The caller holds the runtime lock from admission through completion.
    /// An exact replay may carry a newer envelope around the same terminal result.
    fn execute<T, R>(
        &mut self,
        admission: Admission<'_>,
        fingerprint: String,
        runtime: &mut T,
        preflight: impl FnOnce(&T) -> crate::Result<()>,
        replay: impl FnOnce(&T, &serde_json::Value) -> crate::Result<()>,
        effect: impl FnOnce(&mut T) -> crate::Result<R>,
    ) -> crate::Result<FencedReceipt<R>>
    where
        R: Serialize + DeserializeOwned,
    {
        let Admission {
            scope,
            action,
            rt_op_id,
            authority_fence,
            originating_fence,
            receiver,
            parent_superseded,
        } = admission;
        if !memory_mutation_fence_valid(originating_fence, authority_fence)
            || !super::state::valid_sha256(rt_op_id)
        {
            return Err(AdapterError::Rejected(
                "invalid runtime mutation authority".into(),
            ));
        }
        let parent = match &scope {
            MutationScope::Agent { workspace, .. } => self
                .scopes
                .get(&MutationScope::Workspace(workspace.clone())),
            MutationScope::Credential => self.scopes.get(&MutationScope::Runtime),
            _ => None,
        };
        let parent_barrier = parent.map_or(0, |parent| parent.descendant_barrier);
        let parent_blocked = parent.is_some_and(|parent| parent.descendants_blocked);
        let scope_ledger = self.scopes.entry(scope.clone()).or_default();
        let superseded = || AdapterError::Rejected("runtime mutation parent was superseded".into());
        match memory_mutation_preflight_refusal(
            authority_fence, scope_ledger.current_fence, parent_superseded, parent_blocked,
        ) {
            Some(MemoryMutationPreflightRefusal::StaleFence(current_fence)) => {
                return Err(AdapterError::StaleFence { current_fence });
            }
            Some(MemoryMutationPreflightRefusal::Superseded) => return Err(superseded()),
            None => {}
        }
        preflight(runtime)?;

        let cached = self.receipts.get(rt_op_id);
        let is_new = cached.is_none();
        if let Some(cached) = cached {
            if !memory_cached_replay_key_matches(
                MemoryMutationKey {
                    scope: cached.scope.identity(),
                    action: cached.action,
                    originating_fence: cached.originating_fence,
                    fingerprint: &cached.fingerprint,
                },
                MemoryMutationKey {
                    scope: scope.identity(),
                    action,
                    originating_fence,
                    fingerprint: &fingerprint,
                },
            ) {
                return Err(AdapterError::OperationIdentityConflict(
                    "runtime operation key was admitted with another payload".into(),
                ));
            }
            if !memory_replay_parent_current(
                matches!(scope, MutationScope::Workspace(_)),
                action,
                cached.parent_barrier,
                parent_barrier,
                cached.admission_rank,
                scope_ledger.admissions,
                scope_ledger.descendants_blocked,
            ) {
                return Err(superseded());
            }
            if memory_same_receiver(
                cached.receiver.as_ref().map(receiver_fields),
                receiver.as_ref().map(receiver_fields),
            ) {
                // A replay check can refuse a settled outcome after admitting its fence.
                scope_ledger.current_fence = authority_fence;
                if let Ok(stored) = &cached.result {
                    replay(runtime, stored)?;
                }
                tracing::debug!(
                    action,
                    authority_fence,
                    "replaying runtime mutation receipt"
                );
                let result = serde_json::from_value(cached.result.clone()?)
                    .map_err(|_| AdapterError::Rejected("invalid stored runtime receipt".into()))?;
                return Ok(FencedReceipt::new(authority_fence, result));
            }
            if !memory_successor_receiver(
                matches!(scope, MutationScope::Runtime),
                action,
                authority_fence,
                scope_ledger.current_fence,
                cached.receiver.as_ref().map(receiver_fields),
                receiver.as_ref().map(receiver_fields),
            ) {
                return Err(AdapterError::Rejected(
                    "runtime mutation was admitted on another receiver".into(),
                ));
            }
        } else if !memory_origin_after_horizon(
            originating_fence,
            scope_ledger.origins.get(action).copied(),
        ) {
            return Err(AdapterError::Rejected(
                "runtime mutation is below the replay horizon".into(),
            ));
        }
        scope_ledger.current_fence = authority_fence;
        if is_new {
            scope_ledger.admissions += 1;
            scope_ledger.origins.insert(action, originating_fence);
        }
        tracing::debug!(action, authority_fence, "admitted runtime mutation");
        if let Some(access) = memory_workspace_descendant_access(action, None) {
            scope_ledger.descendants_blocked = !access;
            scope_ledger.descendant_barrier += 1;
        }
        let result = effect(runtime).and_then(|receipt| {
            serde_json::to_value(&receipt)
                .map(|stored| (receipt, stored))
                .map_err(|_| AdapterError::Rejected("cannot encode runtime receipt".into()))
        });
        if let Some(access) = memory_workspace_descendant_access(action, Some(result.is_ok())) {
            scope_ledger.descendants_blocked = !access;
        }
        let stored = match &result {
            Ok((_, receipt)) => Ok(receipt.clone()),
            Err(error) => Err(error.clone()),
        };
        self.receipts.insert(
            rt_op_id.to_owned(),
            MutationReceipt {
                scope,
                action,
                originating_fence,
                fingerprint,
                admission_rank: scope_ledger.admissions,
                parent_barrier,
                receiver,
                result: stored,
            },
        );
        scope_ledger.completion_order.retain(|key| key != rt_op_id);
        scope_ledger.completion_order.push_back(rt_op_id.to_owned());
        if memory_mutation_receipt_limit_exceeded(scope_ledger.completion_order.len()) {
            if let Some(evicted) = scope_ledger.completion_order.pop_front() {
                self.receipts.remove(&evicted);
            }
        }
        result.map(|(receipt, _)| FencedReceipt::new(authority_fence, receipt))
    }
}

impl InMemoryHostedBackend {
    // formal: blocked — Tokio mutex and backend effects call memory_mutation_followup,
    // memory_replayed_agent_fence, memory_target_superseded and memory_action_binds_receiver.
    pub(super) async fn mutate<P, R>(
        &self,
        handle: &RuntimeHandle,
        scope: MutationScope,
        action: &'static str,
        envelope: &FencedRequest<P>,
        effect: impl FnOnce(&mut MemoryRuntime, &P) -> crate::Result<R>,
    ) -> crate::Result<FencedReceipt<R>>
    where
        P: MutationPayload + Sync,
        R: Serialize + DeserializeOwned,
    {
        let slot = match &scope {
            MutationScope::Agent { slot, .. } => Some(slot),
            _ => None,
        };
        state::check_authority(slot).await?;
        let mut runtimes = self.runtimes.lock().await;
        let runtime = runtimes
            .get_mut(handle)
            .ok_or_else(|| AdapterError::Unavailable("runtime is absent".into()))?;
        let provenance = envelope.provenance.as_ref().ok_or_else(|| {
            AdapterError::Rejected("runtime mutation requires receiver provenance".into())
        })?;
        if !matches!(scope, MutationScope::Agent { .. }) && provenance.workspace_id.is_some() {
            return Err(AdapterError::Rejected(
                "invalid runtime mutation target".into(),
            ));
        }
        let receiver = state::runtime_identity(runtime)?;
        if !memory_same_receiver(
            Some(receiver_fields(&receiver)),
            Some(receiver_fields(&provenance.runtime)),
        ) {
            return Err(AdapterError::AccessRevoked);
        }
        if slot.is_none() {
            let owner = super::super::sandbox_owner::matching_sandbox_owner(handle, &receiver)?;
            // Record presented requests once the receiver and owner agree, even
            // when the ledger later refuses or replays the effect.
            if let Some(observation) = self.credential_requests.get() {
                P::observe_credential_request(observation, handle, envelope, owner.as_ref());
            }
            self.sandbox_mutations.lock().unwrap().push((action, owner));
        }
        let (removed, bound, purged, planned) = match &scope {
            MutationScope::Agent { workspace, slot } => (
                runtime.removed_workspaces.contains(workspace),
                runtime.worktree_bindings.get(slot).map(|binding| binding.workspace_id.as_str()),
                runtime.purged_slots.get(slot).map(String::as_str),
                envelope.request.workspace_name()
                    .and_then(|name| runtime.workspaces.get(name))
                    .map(|actual| actual.workspace_id.as_str()),
            ),
            MutationScope::Workspace(workspace) => (
                runtime.removed_workspaces.contains(workspace), None, None, None,
            ),
            _ => (false, None, None, None),
        };
        let parent_superseded = memory_target_superseded(
            scope.identity(), action, removed, bound, purged, planned,
        );
        let receiver = memory_action_binds_receiver(action).then_some(receiver);
        let admission = Admission {
            scope,
            action,
            rt_op_id: envelope.request.rt_op_id(),
            authority_fence: envelope.authority_fence,
            originating_fence: provenance.originating_fence,
            receiver,
            parent_superseded,
        };
        // Move the ledger out under the lock so a synchronous effect can update
        // its runtime without borrowing the admission state.
        let fingerprint = envelope.request.fingerprint()?;
        state::require_current_authority()?;
        let mut ledger = std::mem::take(&mut runtime.ledger);
        let mut executed = false;
        let receipt = ledger.execute(
            admission,
            fingerprint,
            runtime,
            |runtime| envelope.request.before_admission(runtime),
            |runtime, receipt| envelope.request.validate_replay(runtime, receipt),
            |runtime| {
                executed = true;
                effect(runtime, &envelope.request)
            },
        );
        runtime.ledger = ledger;
        let followup = memory_mutation_followup(action, executed, receipt.is_ok());
        if matches!(followup, MemoryMutationFollowup::AppliedReopen) {
            if let Some(effects) = self.applied_reopens.get() {
                effects.lock().unwrap().push((
                    envelope.request.rt_op_id().to_owned(),
                    provenance.runtime.clone(),
                ));
            }
        }
        if matches!(followup, MemoryMutationFollowup::AgentReplay) {
            for agent in runtime.agents.values_mut() {
                if let Some(fence) = memory_replayed_agent_fence(
                    agent.running,
                    &agent.boot_id,
                    &runtime.boot_id,
                    &agent.rt_op_id,
                    envelope.request.rt_op_id(),
                    agent.accepted_fence,
                    envelope.authority_fence,
                ) {
                    agent.accepted_fence = fence;
                }
            }
        }
        if matches!(
            followup,
            MemoryMutationFollowup::AppliedReopen | MemoryMutationFollowup::AppliedOther
        ) && self
            .lost_lifecycle_responses
            .get()
            .is_some_and(|losses| losses.take(handle, envelope.request.rt_op_id()))
        {
            return Err(AdapterError::Unavailable(
                "runtime lifecycle response lost after effect".into(),
            ));
        }
        receipt
    }

    /// Each Sandbox-scoped mutation sent to this backend, in order, with the
    /// Sandbox owner its transport presents as the ownership header, if any.
    #[doc(hidden)]
    pub fn sandbox_mutations(
        &self,
    ) -> Vec<(
        &'static str,
        Option<crate::owner_protocol::SandboxTransportOwner>,
    )> {
        self.sandbox_mutations.lock().unwrap().clone()
    }
}

#[cfg(test)]
#[path = "memory_authority_tests.rs"]
mod tests;
    };
}
