#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

//! Protocol-independent foundations retained during the CMA domain rebuild.
//!
//! The resource aggregates are introduced by issue #802. Until then this
//! crate deliberately exposes only identity, authorization, audit-detail,
//! idempotency, time, and pressure primitives that do not presume a resource
//! hierarchy.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod account_deletion;
pub mod account_presence;
pub use cma_platform::{activity, activity_service, platform, platform_service, runtime_switches};
mod activity_coverage {
    pub use cma_types::{ActivityPage, ActivityRetention};
}
pub use cma_types::activity_detail;
pub mod admission;
/// Compatibility paths for Agent ownership coordination.
pub mod agent_ownership {
    pub mod placement;

    pub use cma_operation_runner::agent_ownership::cleanup_pacing::BackgroundHandoffError;
    pub use cma_operation_runner::agent_ownership::{
        bounded, execution_authority, execution_owner, observe_transport, observed_transport,
        receiver_diagnostics, transport_observation_scope, Authority, ChallengeRenewal,
        ConfirmedMembership, ForeignReconciliationOwners, HeartbeatError, LifecycleLeaseClaim,
        LifecycleResource, MaintenancePolicy, Member, Membership, MembershipUpdate,
        OwnershipCoordinator, OwnershipError, OwnershipFailure, OwnershipLease, OwnershipStore,
        OwnershipToken, ReconciliationOwner, RenewalBatch, RetirementIntent, Settlement,
        TrackedLifecycleLease, DEFAULT_LEASE_MS, DEFAULT_MAX_OWNED_AGENTS, HEARTBEAT_INTERVAL_MS,
        MEMBER_LEASE_MS, PROTOCOL_VERSION, STORE_DEADLINE_MS,
    };
    pub use placement::{
        AgentPlacementTarget, DuePage, ParentPlacement, ScopedCandidate, ScopedCursor, WorkScope,
    };

    pub type MaintenanceStep = cma_operation_runner::agent_ownership::MaintenanceStep<Authority>;

    #[cfg(feature = "qualification-hooks")]
    pub use cma_operation_runner::agent_ownership::{
        qualification_owner_digest, CapturedOwner, RenewalWindow,
    };
    /// The Runner compiles this fixture only for its own tests.
    #[cfg(any(test, feature = "test-support"))]
    #[path = "../../../cma-operation-runner/src/agent_ownership/coordination/test_support.rs"]
    pub mod test_support;
}
pub use cma_types::authz;
pub use cma_usage::billing_authority;
pub mod binding_diagnostics;
pub mod bot_setups;
pub mod bots;
pub mod budget;
pub mod capabilities;
pub use cma_usage::capacity_bounds;
pub mod clock;
pub use cma_usage::deployment_capacity;
pub mod diagnostic_context;
pub mod directory;
#[path = "document_artifacts/integration.rs"]
pub mod document_artifacts;
pub use cma_types::error;
pub mod event;
mod event_kinds;
pub mod gateway_interactions;
pub mod gateway_records;
pub mod guild_shares;
pub use cma_types::ids;
pub mod inventory;
pub mod legal_consent;
pub use cma_usage::limits;
pub mod log;
pub mod operation;
pub use cma_types::operation_keys;
pub use cma_types::paging;
pub use cma_types::pressure;
pub use cma_types::pressure_service;
#[cfg(test)]
mod platform_compatibility_tests;
pub mod profiles;
#[cfg(feature = "qualification-hooks")]
pub mod qualification;
pub mod released_runtime;
pub mod resource_access;
mod retry_schedule;
pub mod sandbox;
pub use cma_usage::sandbox_metrics;
pub mod sandbox_usage;
pub mod sandbox_usage_cursor;
pub use cma_usage::sandbox_usage_evidence;
pub mod sandbox_usage_service;
pub mod sequence;
pub mod signed_delivery;
pub mod trigger_domain;
pub mod warm_pool {
    pub use cma_pools::warm_pool::decide_admission as admit;
    pub use cma_pools::warm_pool::{
        pool_shard_id, validate_status_transition, CandidatePromotionError, LaneCandidateRelease,
        LaneRelease, LaneReleaseStatus, PermitAdmission, PoolClaimLease, PoolMutationPermit,
        PoolOpKind, PoolOpLease, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest,
        WarmPoolAdmissionState, WarmPoolHolder, WarmPoolLane, WarmPoolMode, WarmPoolModelError,
        WarmPoolPoint, WarmPoolStatus, WarmPoolTarget, WarmPoolTransitionError,
        CANDIDATE_PREWARM_DEADLINE_MS, DEFAULT_COLD_IDLE_TTL_MS, DEFAULT_SUPERSEDED_COOLDOWN_MS,
        LANE_RELEASE_ACTIVE_STATUS, MAX_TARGET_REPLICAS, SHARD_BUCKET_COUNT,
        SYSTEM_WARM_POOL_OWNER_ID, TERMINAL_STATUS_NAMES,
    };
}

pub use activity::{
    ActivityAction, ActivityChannel, ActivityId, ActivityOutcome, ActivityQuery, ActivityRecord,
    ActivityResult, ActivitySummary, ActivityTarget, ACTIVITY_OUTCOME_UNCONFIRMED,
    DEFAULT_ACTIVITY_LIMIT, MAX_ACTIVITY_LIMIT,
};
pub use activity_coverage::{ActivityPage, ActivityRetention};
pub use activity_detail::{ActivityDetail, DetailKey};
pub use activity_service::{ActivityService, ActivityStore};
pub use authz::{Authorization, Caller, Capability};
pub use capabilities::{RuntimeCapabilities, RuntimeCapability};
pub use capacity_bounds::{CapacityBounds, CapacityDimension, OutOfBounds, RequestedCapacity};
pub use clock::{now_rfc3339, rfc3339_at, seconds_from_rfc3339};
pub use cma_sandbox_domain::agent_preference_record::valid_title as valid_agent_title;

/// Shared refusal for user-supplied Agent names on creation and rename.
pub const INVALID_AGENT_NAME: &str = "name must contain 1 to 64 Unicode characters, with no leading or trailing whitespace and no control characters";

pub use deployment_capacity::{AvailableCapacity, DeploymentCapacity, ReservedCapacity};
pub use directory::{
    DirectoryQuery, PublicIdentity, RegisteredUser, UserDirectory, UserDirectoryStore,
};
pub use error::CoreError;
pub use event::{Event, EventKind, PressureDimension};
pub use gateway_records::{
    GatewayRecord, GatewayRecordHead, GatewayRecordService, GatewayRecordStore,
    MAX_GATEWAY_RECORD_BLOB_BYTES, MAX_GATEWAY_RECORD_PAGE_SIZE, MIN_GATEWAY_RECORD_BLOB_BYTES,
};
pub use ids::{
    AgentId, AgentProfileId, LaunchId, SandboxId, SandboxProfileId, ServiceHandoffId, ServiceId,
    SkillId, SubjectId, WorkspaceId, WorkspaceProfileId, WorktreeId, DELETED_ACCOUNT_SUBJECT,
};
pub use inventory::{ProviderInventory, RuntimeEntry, RuntimeInventory, RuntimeStatus};
pub use limits::CountLimit;
pub use log::{EventLog, EventStore};
pub use operation::{OperationClaim, OperationReservation, OperationStore, StoreError};
pub use operation_keys::{
    ingress_payload_digest, pool_shard_id, sandbox_shard_id, CompensationDebtKind, DerivedOpKey,
    DeterministicKeyTree, OutboxStatus, SHARD_BUCKET_COUNT,
};
pub use paging::{Page, PageRequest, DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE};
pub use platform::{
    CheckpointSettings, InactivitySettings, MarketplaceSettings, PlatformDefaults, PlatformLimits,
    PlatformSettings, RetentionSettings, TriggerSettings, DEFAULT_AGENT_PROFILE_ID,
    DEFAULT_CHECKPOINT_INTERVAL_SECONDS, DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID,
    DEFAULT_WORKSPACE_PROFILE_ID, MAX_PAUSE_AFTER_SECONDS, MAX_SANDBOX_LIMIT,
    MIN_PAUSE_AFTER_SECONDS,
};
pub use platform_service::{
    PlatformSettingChange, PlatformSettingChanges, PlatformSettingsService, PlatformSettingsStore,
    StoredPlatformSettings,
};
pub use pressure::{
    CpuPressure, CpuPressurePolicy, CpuPressureSample, CpuPressureTransition,
    InvalidPressurePolicy, MemoryPressure, MemoryPressurePolicy, PressureSample,
    PressureTransition,
};
pub use pressure_service::{PressureEdges, PressureMonitor};
pub use sequence::Sequences;

pub mod dependency_diagnostics;
pub mod event_workers;

// Shared process diagnostics for the adapter, recorder and event transport.
pub use layer3_adapter::terminal_observation;
