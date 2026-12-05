//! Shared request, outcome, and error types for `WarmPoolV2Store`.

use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::{
    warm_pool::{
        CandidatePromotionError, PoolOpLease, WarmPoolLane, WarmPoolStatus,
        WarmPoolTransitionError,
    },
    SandboxId, SubjectId,
};

use super::documents::{AdminSettledOutcome, LaneReleaseDoc, WarmPoolTargetDoc};
use crate::{
    sandbox::worker::fenced_timeout::OperationContext,
    store::outbox_debts::WriterError,
};

/// Errors produced by Warm Pool v2 durable store operations.
#[derive(Debug, thiserror::Error)]
pub(crate) enum WarmPoolV2StoreError {
    #[error("warm pool store input or document is invalid: {0}")]
    Invalid(&'static str),
    #[error("warm pool target or lane record not found")]
    NotFound,
    #[error("warm pool target is not writable in status `{status}`")]
    NotWritable { status: WarmPoolStatus },
    #[error("warm pool operation conflicts with current durable state: {0}")]
    Conflict(&'static str),
    #[error("warm pool or sandbox operation fence is stale")]
    StaleFence,
    #[error("warm pool or sandbox operation was superseded")]
    Superseded,
    #[error("warm pool status transition rejected: {0}")]
    Transition(#[from] WarmPoolTransitionError),
    #[error("lane candidate promotion rejected: {0}")]
    Promotion(#[from] CandidatePromotionError),
    #[error("outbox debt write failed: {0}")]
    Outbox(#[from] WriterError),
    #[error("warm pool store unavailable: {0}")]
    Unavailable(String),
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}

impl From<GuardedWriteError> for WarmPoolV2StoreError {
    fn from(error: GuardedWriteError) -> Self {
        match error {
            GuardedWriteError::Mongo(error) => Self::Mongo(error),
            GuardedWriteError::Invalid(_) => Self::Invalid("guarded_fence_write"),
        }
    }
}

/// Inputs for Txn-1 Op 1B claim admission under a live Sandbox operation fence.
#[derive(Debug, Clone)]
pub(crate) struct Op1BClaimGuardInput {
    pub ctx: OperationContext,
    pub owner_id: SubjectId,
    pub pool_id: String,
    pub allow_cold_fallback_activation: bool,
    pub now_ms: i64,
}

/// Inputs for Txn-1 prepared-buffer refill (`PoolOp 6`) under `__cma_system_warm_pool__`.
#[derive(Debug, Clone)]
pub(crate) struct PreparedRefillGuardInput {
    pub sandbox_id: SandboxId,
    pub op_id: String,
    pub op_fence: u64,
    pub generation: u64,
    pub pool_id: String,
    pub now_ms: i64,
}

/// Durable receipt committed by Txn-1 before any Layer-3 claim I/O is dispatched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClaimGuardReceipt {
    pub claim_key: String,
    pub claim_name: String,
    pub pool_id: String,
    pub debt_key: String,
    pub op_id: String,
    pub op_fence: u64,
    pub replayed: bool,
    pub promoted_from_preparing: bool,
}

/// Inputs for staging a new lane candidate release (`PoolOp 1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StageLaneCandidateInput {
    pub lane: WarmPoolLane,
    pub pool_id: String,
    pub target_image: String,
    pub isolation_profile_sha256: String,
    pub target_replicas: u32,
    pub op_id: String,
    pub owner_member: String,
    pub now_ms: i64,
}

/// Inputs for promoting a staged lane candidate atomically to active default (`PoolOp 1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromoteLaneCandidateInput {
    pub lane: WarmPoolLane,
    pub expected_lane_fence: u64,
    pub candidate_pool_id: String,
    pub candidate_release_seq: u64,
    pub cooldown_ms: i64,
    pub now_ms: i64,
}

/// Inputs for ensuring an on-demand zero-replica cold pool target (`PoolOp 3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EnsureColdTargetInput {
    pub pool_id: String,
    pub lane: WarmPoolLane,
    pub image: String,
    pub isolation_profile_sha256: String,
    pub idle_ttl_ms: Option<i64>,
    pub op_id: String,
    pub owner_member: String,
    pub now_ms: i64,
}

/// Inputs for a guarded warm-pool lifecycle status transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PoolStatusTransitionInput {
    pub pool_id: String,
    pub expected_fence: u64,
    pub from: WarmPoolStatus,
    pub to: WarmPoolStatus,
    pub retire_eligible_after_ms: Option<i64>,
    pub now_ms: i64,
}

/// Coordinates to settle an admitted admin idempotency row in `operation_claims`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdminOpSettlementKey {
    pub subject: String,
    pub route: String,
    pub idempotency_key: String,
    pub status_code: u16,
}

/// Reconciler readiness observation persisted under the pool's guarded `op_fence`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReconcileObservation {
    pub observed_ready_replicas: u32,
    pub observed_spec_replicas: u32,
    pub last_error: Option<String>,
    pub settle_admin_op: Option<AdminOpSettlementKey>,
    pub now_ms: i64,
}

/// Admin write intent evaluated against the 5-state concurrency matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AdminPoolWriteKind {
    CreateOrUpdate {
        image: String,
        lane: WarmPoolLane,
        target_replicas: u32,
        isolation_profile_sha256: String,
    },
    Resize {
        target_replicas: u32,
    },
    Delete,
}

/// Idempotent admin mutation request backed by `operation_claims`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdminPoolWriteRequest {
    pub subject: String,
    pub route: String,
    pub idempotency_key: String,
    pub pool_id: String,
    pub op_id: String,
    pub owner_member: String,
    pub kind: AdminPoolWriteKind,
    pub now_ms: i64,
}

/// Outcome of 3-state admin idempotency admission (`operation_claims`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AdminAdmitOutcome {
    Accepted {
        target: WarmPoolTargetDoc,
        is_replay: bool,
    },
    SettledReplay {
        target: WarmPoolTargetDoc,
        outcome: AdminSettledOutcome,
    },
    PayloadMismatch,
    PoolNotWritable {
        status: WarmPoolStatus,
    },
}

/// Outcome of staging a replacement lane release candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaneStageOutcome {
    pub lane: LaneReleaseDoc,
    pub candidate_target: WarmPoolTargetDoc,
    pub preempted_pool_id: Option<String>,
}

/// Outcome of atomically promoting a staged lane candidate to active default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LanePromotionOutcome {
    pub lane: LaneReleaseDoc,
    pub promoted_pool_id: String,
    pub superseded_pool_id: Option<String>,
}

/// Outcome of attempting to acquire or take over a pool's `op_lease`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpLeaseTakeoverOutcome {
    Acquired { lease: PoolOpLease },
    NotDue,
    StaleOrTerminal,
}
