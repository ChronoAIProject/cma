//! Process-local coordination for Agent ownership.

pub mod acquisition_locks;
pub mod acquisition_ops;
pub mod acquisition_rules;
pub mod batch_commit;
pub mod batch_observation;
pub mod batch_write;
pub mod challenge_renewal;
pub mod challenge_rules;
pub mod cleanup_pacing;
pub mod coordinator_lifecycle;
pub mod coordinator_reconciliation;
mod coordinator_slot;
mod coordination;
pub mod coordinator_rules;
pub mod transport_rules;
pub mod diagnostic_rules;
pub mod readiness_rules;
pub mod settlement_rules;
pub mod effect_owner_rules;
pub mod failure_record;
pub mod handoff_rules;
pub mod acquire_rules;
#[cfg(test)]
pub use coordination::test_support;
pub mod heartbeat_diagnostics;
pub mod heartbeat_receipt;
pub mod heartbeat_retry;
pub mod incarnation;
pub mod lease_operation;
pub mod local_custody_rules;
pub mod maintenance_rules;
pub mod member_admission;
mod member_session;
pub mod member_session_rules;
pub mod member_store_rules;
pub mod member_timing;
pub mod member_turns;
pub mod member_write_diagnostics;
pub mod member_view_rules;
pub mod membership_lifecycle;
mod observations;
pub mod owner_observation;
mod policy;
pub mod provenance;
pub mod receiver_binding;
pub mod receiver_containment;
pub mod record_rules;
pub mod records;
pub mod renewal_diagnostics;
pub mod renewal_settlement;
pub mod store;
pub mod store_renewal_rules;
mod validity;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use cma_types::AgentId;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

pub use coordination::{
    bounded, execution_authority, execution_owner, receiver_diagnostics, Authority, ChallengeRenewal,
    ConfirmedMembership, ForeignReconciliationOwners, HeartbeatError, LifecycleLeaseClaim,
    LifecycleResource, Member, Membership, MembershipUpdate, OwnershipCoordinator, OwnershipError,
    OwnershipFailure, OwnershipStore, ParentPlacement, ReconciliationOwner, RenewalBatch,
    TrackedLifecycleLease, DEFAULT_LEASE_MS, DEFAULT_MAX_OWNED_AGENTS, MEMBER_LEASE_MS,
    PROTOCOL_VERSION,
};
#[cfg(feature = "qualification-hooks")]
pub use coordination::{qualification, qualification_owner_digest, CapturedOwner, RenewalWindow};

pub use coordinator_slot::{slot_retains_authority, Slot};
pub use observations::{observe_transport, observed_transport, transport_observation_scope};
pub use policy::{MaintenancePolicy, MaintenanceStep, RetirementIntent, Settlement};
pub use validity::{
    validity_deadline, validity_is_receiver_cancelled, validity_is_unpublished,
    validity_observe_at_span, validity_retirement_state, validity_signal_at_span, Validity,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HEARTBEAT_INTERVAL_MS: u64 = 3_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STORE_DEADLINE_MS: u64 = 2_000;
pub const MAX_SANDBOX_LIFECYCLE_AGENTS: usize = 256;

// formal: blocked — Sample both saturating Tokio durations and apply signed_duration_difference_ns to their exact seconds and fractional nanoseconds. | ownership::lease_span_is_strictly_positive
pub fn remaining_ns(deadline: Instant, sample: Instant) -> i128 {
    let ahead = deadline.saturating_duration_since(sample);
    let behind = sample.saturating_duration_since(deadline);
    crate::ownership::signed_duration_difference_ns(
        (ahead.as_secs(), ahead.subsec_nanos()),
        (behind.as_secs(), behind.subsec_nanos()),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipToken {
    pub agent_id: AgentId,
    pub instance_id: String,
    pub epoch: u64,
    pub protocol: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipLease {
    pub token: OwnershipToken,
    pub expires_at_ms: i64,
}

impl OwnershipToken {
    // formal: no decision — Borrow the four stored owner fields, viewing AgentId as text.
    pub fn identity(&self) -> crate::ownership::OwnerIdentity<'_> {
        crate::ownership::OwnerIdentity {
            agent_id: self.agent_id.as_str(),
            instance_id: &self.instance_id,
            epoch: self.epoch,
            protocol: self.protocol,
        }
    }
}
