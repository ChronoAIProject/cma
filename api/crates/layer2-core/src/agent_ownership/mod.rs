//! Compatibility paths for Agent ownership coordination.

pub mod placement;

pub use cma_operation_runner::agent_ownership::{
    bounded, execution_authority, execution_owner, observe_transport, observed_transport,
    receiver_diagnostics, transport_observation_scope, Authority, ChallengeRenewal,
    ConfirmedMembership, ForeignReconciliationOwners, HeartbeatError, LifecycleLeaseClaim,
    LifecycleResource, MaintenancePolicy, Member, Membership, MembershipUpdate, OwnershipCoordinator,
    OwnershipError, OwnershipFailure, OwnershipLease, OwnershipStore, OwnershipToken,
    ReconciliationOwner, RenewalBatch, RetirementIntent, Settlement, TrackedLifecycleLease,
    DEFAULT_LEASE_MS, DEFAULT_MAX_OWNED_AGENTS, HEARTBEAT_INTERVAL_MS, MEMBER_LEASE_MS,
    PROTOCOL_VERSION, STORE_DEADLINE_MS,
};
pub use cma_operation_runner::agent_ownership::cleanup_pacing::BackgroundHandoffError;
pub use placement::{AgentPlacementTarget, DuePage, ParentPlacement, ScopedCandidate, ScopedCursor, WorkScope};

pub type MaintenanceStep = cma_operation_runner::agent_ownership::MaintenanceStep<Authority>;

#[cfg(feature = "qualification-hooks")]
pub use cma_operation_runner::agent_ownership::{qualification_owner_digest, CapturedOwner, RenewalWindow};
#[cfg(any(test, feature = "test-support"))]
#[path = "../../../cma-operation-runner/src/agent_ownership/coordination/test_support.rs"]
pub mod test_support;
