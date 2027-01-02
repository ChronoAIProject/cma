//! Domain contracts for warm capacity pools, lane releases, and claim leases.

mod admission;
mod failpoint;
mod lane_release;
pub(super) mod lease;
mod model;

pub use admission::{
    decide_admission, validate_status_transition, WarmPoolAdmissionDecision,
    WarmPoolAdmissionRequest, WarmPoolAdmissionState, WarmPoolTransitionError,
};
pub use cma_types::operation_keys::{pool_shard_id, SHARD_BUCKET_COUNT};
pub use failpoint::{WarmPoolHolder, WarmPoolPoint};
pub use lane_release::{
    CandidatePromotionError, LaneCandidateRelease, LaneRelease, LaneReleaseStatus,
    LANE_RELEASE_ACTIVE_STATUS,
};
pub use lease::{
    lease_fault, select_promotion_lease, target_lease_step, LeaseFault, PermitAdmission,
    PoolClaimLease, PoolMutationPermit, PoolOpKind, PoolOpLease, PromotionLeaseAction,
    PromotionLeaseRefusal, TargetLeaseStep,
};
pub use model::{
    next_signed_u64, WarmPoolLane, WarmPoolMode, WarmPoolModelError, WarmPoolStatus, WarmPoolTarget,
    CANDIDATE_PREWARM_DEADLINE_MS, DEFAULT_COLD_IDLE_TTL_MS, DEFAULT_SUPERSEDED_COOLDOWN_MS,
    MAX_TARGET_REPLICAS, SYSTEM_WARM_POOL_OWNER_ID, TERMINAL_STATUS_NAMES,
};

#[cfg(verus_keep_ghost)]
include!("mod_spec.rs");
