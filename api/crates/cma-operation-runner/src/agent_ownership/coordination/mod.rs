//! Internal, versioned authority for an Agent transport across manager instances.
//!
//! These records are deliberately separate from the public Agent aggregate.
//! A token identifies an authority; possession alone is never proof it is live.

use crate::agent_ownership::heartbeat_retry;
use crate::agent_ownership::lease_operation;
use crate::agent_ownership::readiness_rules::{heartbeat_answer, heartbeat_refused_as};
pub use crate::agent_ownership::{
    MaintenancePolicy, OwnershipLease, OwnershipToken, RetirementIntent, Settlement,
    HEARTBEAT_INTERVAL_MS, STORE_DEADLINE_MS,
};
use cma_sandbox_domain::placement::AgentPlacementTarget;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
pub type MaintenanceStep = crate::agent_ownership::MaintenanceStep<Authority>;
mod authority;
pub use authority::{execution_authority, execution_owner, Authority};
#[cfg(test)]
#[path = "cleanup_pacing_tests.rs"]
mod cleanup_pacing_tests;
mod coordinator;
pub mod receiver_diagnostics;
mod transport;
pub use coordinator::ForeignReconciliationOwners;
pub use coordinator::{
    bounded, ConfirmedMembership, LifecycleLeaseClaim, LifecycleResource, MembershipUpdate,
    OwnershipCoordinator, TrackedLifecycleLease,
};
#[cfg(feature = "qualification-hooks")]
pub use coordinator::{qualification_owner_digest, CapturedOwner, RenewalWindow};

use cma_types::{AgentId, SandboxId};

#[cfg(feature = "qualification-hooks")]
pub mod qualification;

use crate::agent_ownership::remaining_ns;
use crate::ownership::{live_owner_lifetime, select_serving_member};
pub use cma_sandbox_domain::ownership::{Member, Membership, OwnershipError, PROTOCOL_VERSION};
pub use layer3_adapter::owner_protocol::OwnershipFailure;

impl lease_operation::LeaseStore for dyn OwnershipStore {
    // formal: no decision — Ask the store for its members.
    async fn membership(&self) -> Result<Membership, OwnershipError> {
        OwnershipStore::membership(self).await
    }

    // formal: no decision — Ask the store for the placement of the Agent.
    async fn placement_target(
        &self,
        agent: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        OwnershipStore::placement_target(self, agent).await
    }

    // formal: no decision — Report whether the store resolves parents.
    fn has_parent_placement(&self) -> bool {
        self.parent_placement().is_some()
    }

    // formal: no decision — Pass the acquisition on to the store.
    async fn acquire(
        &self,
        agent: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        OwnershipStore::acquire(self, agent, instance).await
    }

    // formal: no decision — Pass the acquisition of the exact placement on to the store.
    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        OwnershipStore::acquire_target(self, target, instance).await
    }

    // formal: no decision — Pass the renewal of the exact owner on to the store.
    async fn renew_for_custody(
        &self,
        token: &OwnershipToken,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        OwnershipStore::renew_for_custody(self, token).await
    }
}

// The receiver starts its shorter monotonic deadline before this lease is
// renewed at Mongo. Takeover still requires actual expiry or proved revocation.
pub const DEFAULT_LEASE_MS: u64 = 15_000;
pub const MEMBER_LEASE_MS: u64 = DEFAULT_LEASE_MS;
pub const DEFAULT_MAX_OWNED_AGENTS: u32 = 256;

pub use crate::agent_ownership::coordinator_reconciliation::ReconciliationOwner;

pub type RenewalBatch = super::batch_write::RenewalBatchReceipt<Vec<OwnershipLease>>;

/// Failure of a serving heartbeat with a caller-supplied cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum HeartbeatError {
    #[cfg_attr(not(verus_keep_ghost), error("{}", HEARTBEAT_DEADLINE_MESSAGE))]
    Deadline,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Store(#[cfg_attr(not(verus_keep_ghost), from)] OwnershipError),
}

const HEARTBEAT_DEADLINE_MESSAGE: &str = "ownership operation exceeded its deadline";

impl HeartbeatError {
    // formal: core — Report the end of a heartbeat as an ownership error under the fixed message. | agent_ownership::readiness_rules::heartbeat_refused_as
    pub fn into_ownership_error(self) -> OwnershipError {
        heartbeat_refused_as(self, HEARTBEAT_DEADLINE_MESSAGE.into())
    }
}

/// An unpolled renewal of the exact token, owned independently of the receiver waiter.
pub type ChallengeRenewal =
    futures_util::future::BoxFuture<'static, Result<Option<OwnershipLease>, OwnershipError>>;

/// Resolve placement from the persisted parent and one membership sample.
pub trait ParentPlacement: Send + Sync {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError>;
}

/// The production adapter uses majority writes and transaction fences. A released
/// owner row retains its epoch forever; acquisition must never reset that counter.
#[async_trait::async_trait]
pub trait OwnershipStore: Send + Sync {
    /// Independent rollout control; disabling diagnostics never disables fencing.
    // formal: no decision — Leave the diagnostics off.
    fn receiver_diagnostics_enabled(&self) -> bool {
        false
    }

    async fn register(&self, member: Member) -> Result<Membership, OwnershipError>;
    /// Expired membership cannot be resurrected. A restarted process uses a new ID.
    async fn heartbeat(
        &self,
        instance_id: &str,
        draining: bool,
    ) -> Result<Membership, OwnershipError>;
    /// Use the caller's cutoff for admission, the serving write and its readback.
    /// Report expiry of that budget as a deadline even when the store observes it first.
    async fn heartbeat_until(
        &self,
        instance_id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError>;
    /// Pair the server clock in the returned membership with a conservative
    /// local start of its read. Stores that read after writing can narrow it.
    // formal: blocked — Sample the clock, then await heartbeat_until in the boxed future of the store trait. | store_defaults::a_heartbeat_ends_at_its_write_cutoff
    async fn heartbeat_sample_until(
        &self,
        instance_id: &str,
        until: tokio::time::Instant,
    ) -> Result<(tokio::time::Instant, Membership), HeartbeatError> {
        let started = tokio::time::Instant::now();
        self.heartbeat_until(instance_id, until)
            .await
            .map(|membership| (started, membership))
    }
    /// Only a store that can separate a settled write from its readback may
    /// use the remaining lease to finish reading. Other stores keep the earlier cutoff.
    // formal: blocked — Await the heartbeat under the timer of its write cutoff in the boxed future of the store trait. heartbeat_answer decides its end. | store_defaults::a_heartbeat_ends_at_its_write_cutoff
    async fn heartbeat_with_readback(
        &self,
        instance_id: &str,
        write_until: tokio::time::Instant,
        _read_until: tokio::time::Instant,
    ) -> Result<(tokio::time::Instant, Membership), HeartbeatError> {
        let heartbeat = self.heartbeat_sample_until(instance_id, write_until);
        let answer = tokio::time::timeout_at(write_until, heartbeat).await;
        heartbeat_answer(answer.ok())
    }
    async fn membership(&self) -> Result<Membership, OwnershipError>;
    /// Confirm that the exact single-use member ID has expired or is absent.
    // formal: blocked — Refuse an unsupported proof in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn member_expiry_confirmed(&self, _instance_id: &str) -> Result<bool, OwnershipError> {
        Err(OwnershipError::Unavailable(
            "member expiry proof is unsupported".into(),
        ))
    }
    async fn owner(&self, agent_id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError>;
    /// A page of observations may defer background work. Missing observations
    /// always fall back to ordinary acquisition.
    // formal: blocked — Observe no owner in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn reconciliation_owners(
        &self,
        _ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        Ok(Vec::new())
    }
    /// Permanent custody, including expired and released epochs. Absence of a
    /// live owner never authorizes returning an opted-in Agent to legacy mode.
    async fn has_owner_history(&self, agent_id: &AgentId) -> Result<bool, OwnershipError>;
    /// Returns None for a live peer owner, another preferred member, or capacity.
    /// Missing process-local attachment is never evidence for takeover.
    /// Errors other than Unavailable prove no acquisition committed. If a
    /// store cannot establish the result, it must return Unavailable.
    async fn acquire(
        &self,
        agent_id: &AgentId,
        instance_id: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError>;
    /// Resolve persisted lineage for callers that have only an Agent ID.
    /// Stores without persisted parents can keep using the ID entry point.
    // formal: blocked — Name no placement in the boxed future of the store trait. | store_defaults::a_store_without_placement_acquires_by_the_agent
    async fn placement_target(
        &self,
        _agent_id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        Ok(None)
    }
    /// Acquire authority for the exact persisted Agent and its parent.
    // formal: blocked — Await the acquisition by the Agent alone in the boxed future of the store trait. | store_defaults::a_store_without_placement_acquires_by_the_agent
    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance_id: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.acquire(&target.agent_id, instance_id).await
    }
    // formal: no decision — Resolve no parent.
    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        None
    }
    /// Order a read of exact acquisition custody after any in-flight write
    /// from a completed or cancelled acquisition task. Return this member's
    /// token even when its lease has expired.
    // formal: blocked — Refuse an unsupported reconciliation in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn reconcile_acquisition(
        &self,
        _agent_id: &AgentId,
        _instance_id: &str,
    ) -> Result<Option<OwnershipToken>, OwnershipError> {
        Err(OwnershipError::Unavailable(
            "acquisition custody could not be reconciled".into(),
        ))
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError>;
    /// Return None only when local admission failed before any renewal attempt.
    /// A possibly issued write must still return Unavailable to fence cleanup.
    // formal: blocked — Await the renewal of the exact owner in the boxed future of the store trait. | store_defaults::a_store_without_placement_acquires_by_the_agent
    async fn renew_for_custody(
        &self,
        token: &OwnershipToken,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.renew(token).await.map(Some)
    }
    /// Stores that recognize a confirmed write conflict can use the original receiver
    /// window. Other stores retain their ordinary renewal and cancellation semantics.
    // formal: no decision — Offer no renewal of its own.
    fn challenge_renewal(
        self: std::sync::Arc<Self>,
        _token: &OwnershipToken,
        _until: tokio::time::Instant,
    ) -> Option<ChallengeRenewal> {
        None
    }
    // formal: no decision — Support no batch.
    fn supports_batch_renewal(&self) -> bool {
        false
    }
    // formal: blocked — Refuse an unsupported batch in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn renew_batch(
        &self,
        _tokens: &[OwnershipToken],
    ) -> Result<RenewalBatch, OwnershipError> {
        Err(OwnershipError::Invalid(
            "batch renewal is unsupported".into(),
        ))
    }
    /// Pass the coordinator's absolute cutoff to stores that schedule admission.
    // formal: blocked — Await renew_batch without the cutoff in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn renew_batch_until(
        &self,
        tokens: &[OwnershipToken],
        _until: tokio::time::Instant,
    ) -> Result<RenewalBatch, OwnershipError> {
        self.renew_batch(tokens).await
    }
    /// Can check the entire live set without issuing a renewal transaction.
    // formal: no decision — Support no batch readback.
    fn supports_batch_observation(&self) -> bool {
        false
    }
    /// Observe live exact tokens without extending any lease.
    // formal: blocked — Refuse an unsupported readback in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn observe_renewal_batch(
        &self,
        _tokens: &[OwnershipToken],
    ) -> Result<Vec<OwnershipLease>, OwnershipError> {
        Err(OwnershipError::Unavailable(
            "exact bulk renewal readback is unsupported".into(),
        ))
    }
    /// Refresh an exact set of already-claimed lifecycle operations. An
    /// uncertain outcome must not authorize extending any local lease.
    // formal: blocked — Refuse an unsupported renewal in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn renew_lifecycle_leases(
        &self,
        _member: &str,
        _claims: &[LifecycleLeaseClaim],
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        Err(OwnershipError::Unavailable(
            "lifecycle lease renewal is unsupported".into(),
        ))
    }

    /// Call only after revoking local and receiving-runtime authority.
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError>;
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError>;
    /// Check the exact owner and its serving member and return the shorter
    /// remaining lifetime using the store clock. This read never renews either.
    // formal: blocked — Read membership before ownership through the async store. select_serving_member and live_owner_lifetime decide the result. | ownership::serving_member_and_owner_lifetime_keep_first_match_and_strict_expiry
    async fn live_lease_remaining_ms(&self, token: &OwnershipToken) -> Result<u64, OwnershipError> {
        let membership = self.membership().await?;
        membership.require_compatible()?;
        let member_until =
            select_serving_member(&membership, &token.instance_id).ok_or(OwnershipError::Stale)?;
        let lease = self
            .owner(&token.agent_id)
            .await?
            .ok_or(OwnershipError::Stale)?;
        live_owner_lifetime(
            token.identity(),
            lease.token.identity(),
            membership.now_ms,
            member_until,
            lease.expires_at_ms,
        )
        .ok_or(OwnershipError::Stale)
    }

    /// Atomically retain the first diagnostic for this exact, live owner token.
    /// This must not renew/release authority or change Agent work or retry state.
    // formal: blocked — Refuse an unsupported record in the boxed future of the store trait. | store_defaults::a_store_without_a_proof_never_answers_for_it
    async fn record_receiver_failure(
        &self,
        _token: &OwnershipToken,
        _failure: OwnershipFailure,
    ) -> Result<(), OwnershipError> {
        Err(OwnershipError::Unavailable(
            "receiver diagnostics are not supported".into(),
        ))
    }
}

#[cfg(test)]
mod coordinator_tests;
#[cfg(test)]
pub mod test_support;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod coordinator_race_tests;

#[cfg(test)]
mod receiver_loss_tests;

#[cfg(test)]
mod containment_diagnostic_tests;
#[cfg(test)]
mod containment_test_support;
#[cfg(test)]
mod containment_tests;
#[cfg(test)]
mod drain_containment_tests;
#[cfg(test)]
mod legacy_handoff_tests;
#[cfg(test)]
mod member_expiry_tests;
#[cfg(test)]
mod receiver_settlement_containment_tests;
#[cfg(test)]
mod retirement_containment_tests;
