//! Shared request, outcome, and error types for `WarmPoolV2Store`.

use cma_am_mongo_primitives::guarded::GuardedWriteError;
use cma_pools::{provision_route::StoreFailure, PoolReadError};
use layer2_core::{
    warm_pool::{
        CandidatePromotionError, PoolOpLease, WarmPoolLane, WarmPoolStatus, WarmPoolTransitionError,
    },
    SandboxId, SubjectId,
};
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolConfiguration};

use super::documents::{AdminSettledOutcome, LaneReleaseDoc, WarmPoolTargetDoc};
use crate::{
    sandbox::worker::fenced_timeout::OperationContext, store::outbox_debts::WriterError,
    telemetry::evidence::TxnWindow,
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

impl WarmPoolV2StoreError {
    /// Name the part of this error that decides how a Create goes on.
    // formal: blocked — Map every store error to the tag that the routing rules read. | mongodb::error::Error and thiserror | cma_pools::provision_route decides on the tag, and the match names every variant. | store::warm_pools_v2::types::tests::every_store_error_has_its_own_failure_tag
    pub(crate) fn failure(&self) -> StoreFailure {
        match *self {
            Self::NotWritable { status } => StoreFailure::NotWritable(status),
            Self::StaleFence | Self::Superseded => StoreFailure::CustodyLost,
            Self::Invalid(reason) => StoreFailure::Invalid(reason),
            Self::NotFound
            | Self::Conflict(_)
            | Self::Transition(_)
            | Self::Promotion(_)
            | Self::Outbox(_)
            | Self::Unavailable(_)
            | Self::Mongo(_) => StoreFailure::Other,
        }
    }

    /// The stored reason of a conflict. No other error has one, also not with the same text.
    // formal: blocked — Read the reason of a conflict and of no other store error. | mongodb::error::Error and thiserror | The match names every variant. cma_pools::spare_retirement::recount_spares compares the reason. | store::warm_pools_v2::types::tests::only_a_conflict_has_a_conflict_reason
    pub(super) fn conflict_reason(&self) -> Option<&'static str> {
        match *self {
            Self::Conflict(reason) => Some(reason),
            Self::Invalid(_)
            | Self::NotFound
            | Self::NotWritable { .. }
            | Self::StaleFence
            | Self::Superseded
            | Self::Transition(_)
            | Self::Promotion(_)
            | Self::Outbox(_)
            | Self::Unavailable(_)
            | Self::Mongo(_) => None,
        }
    }
}

impl From<PoolReadError> for WarmPoolV2StoreError {
    // formal: blocked — Keep the original driver error or invalid field. | mongodb::error::Error and PoolReadError | Each Pools failure maps to the corresponding store variant without changing its payload. | store::warm_pools_v2::types::tests::native_pool_read_errors_keep_the_variant_and_payload
    fn from(error: PoolReadError) -> Self {
        match error {
            PoolReadError::Mongo(error) => Self::Mongo(error),
            PoolReadError::Invalid(field) => Self::Invalid(field),
        }
    }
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
    /// Expected `lane_releases.release_seq` for the optional compare-and-swap.
    pub expected_release_seq: Option<u64>,
    pub pool_id: String,
    pub target_image: String,
    pub isolation_profile_sha256: String,
    pub target_replicas: u32,
    pub configuration: Option<NativePoolConfiguration>,
    pub op_id: String,
    pub owner_member: String,
    pub now_ms: i64,
}

/// Inputs for promoting a staged lane candidate atomically to active default (`PoolOp 1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PromoteLaneCandidateInput {
    pub lane: WarmPoolLane,
    pub expected_lane_fence: Option<u64>,
    pub candidate_pool_id: String,
    pub candidate_release_seq: u64,
    pub owner_member: String,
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
    pub configuration: Option<NativePoolConfiguration>,
    pub idle_ttl_ms: Option<i64>,
    pub op_id: String,
    pub owner_member: String,
    pub now_ms: i64,
}

/// Inputs for a guarded warm-pool lifecycle status transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PoolStatusTransitionInput {
    /// Expected selection for a lane-default activation.
    pub expected_selected: Option<bool>,
    pub pool_id: String,
    pub expected_revision: u64,
    /// `Some(fence)` guards an in-flight leased transition; `None` guards an unleased transition.
    pub expected_fence: Option<u64>,
    pub from: WarmPoolStatus,
    pub to: WarmPoolStatus,
    pub retire_eligible_after_ms: Option<i64>,
    pub now_ms: i64,
}

pub(crate) use cma_pools::AdminOpSettlementKey;

/// Reconciler readiness observation persisted under the pool's guarded `op_fence`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReconcileObservation {
    pub observed_ready_replicas: u32,
    pub observed_spec_replicas: u32,
    pub binding: Option<NativePoolBinding>,
    pub last_error: Option<String>,
    pub clear_op_lease_on_success: bool,
    pub settle_admin_op: Option<AdminOpSettlementKey>,
    pub now_ms: i64,
}

pub(crate) use cma_pools::AdminPoolWriteKind;

/// Idempotent admin mutation request backed by `operation_claims`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdminPoolWriteRequest {
    pub subject: String,
    pub route: String,
    /// Absent only for unkeyed resize/reconcile calls that bypass `operation_claims`.
    pub idempotency_key: Option<String>,
    /// Optional caller-supplied `ingress_payload_digest` used verbatim for replay matching.
    pub payload_digest_override: Option<String>,
    pub pool_id: String,
    pub op_id: String,
    pub owner_member: String,
    pub kind: AdminPoolWriteKind,
    pub expected_revision: Option<u64>,
    pub configuration: Option<NativePoolConfiguration>,

    pub now_ms: i64,
}

pub(crate) use layer1_public::rest::admin::warm_pools::DisabledWarmPool;
/// Synchronous lookup in the local informer, sampled for the transaction's actual predecessor.
pub(crate) type PoolReadyCount<'a> = dyn Fn(&str) -> Option<u32> + Sync + 'a;

/// Outcome of 3-state admin idempotency admission (`operation_claims`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AdminAdmitOutcome {
    Ambiguous,
    Accepted {
        target: WarmPoolTargetDoc,
        is_replay: bool,
        disabled_pool: Option<DisabledWarmPool>,
    },
    SettledReplay {
        target: WarmPoolTargetDoc,
        outcome: AdminSettledOutcome,
        disabled_pool: Option<DisabledWarmPool>,
    },
    PayloadMismatch,
    RevisionConflict,
    NotFound,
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
    /// The lane's release sequence before this promotion.
    pub release_seq_before: u64,
    /// The lane operation that held the lease when the promotion committed.
    pub op_id: Option<String>,
    pub op_fence: Option<u64>,
    /// The winning attempt's successful start and confirmed commit.
    pub txn: TxnWindow,
}

/// Outcome of attempting to acquire or take over a pool's `op_lease`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpLeaseTakeoverOutcome {
    Acquired { lease: PoolOpLease },
    NotDue,
    StaleOrTerminal,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_store_error_has_its_own_failure_tag() {
        let draining = WarmPoolStatus::Draining;
        let failure = |error: WarmPoolV2StoreError| error.failure();
        assert_eq!(
            failure(WarmPoolV2StoreError::NotWritable { status: draining }),
            StoreFailure::NotWritable(draining)
        );
        assert_eq!(
            failure(WarmPoolV2StoreError::Invalid("shape")),
            StoreFailure::Invalid("shape")
        );
        for lost in [
            WarmPoolV2StoreError::StaleFence,
            WarmPoolV2StoreError::Superseded,
        ] {
            assert_eq!(failure(lost), StoreFailure::CustodyLost);
        }
        for other in [
            WarmPoolV2StoreError::NotFound,
            WarmPoolV2StoreError::Conflict("revision"),
            WarmPoolTransitionError::TerminalTombstoneImmutable.into(),
            CandidatePromotionError::NoActiveCandidate.into(),
            WriterError::Missing.into(),
            // An error that the Outbox names stale is still an Outbox error here.
            WriterError::StaleFence.into(),
            WarmPoolV2StoreError::Unavailable("down".into()),
            mongodb::error::Error::custom("down").into(),
        ] {
            assert_eq!(failure(other), StoreFailure::Other);
        }
    }

    #[test]
    fn native_pool_read_errors_keep_the_variant_and_payload() {
        assert!(matches!(
            WarmPoolV2StoreError::from(PoolReadError::Invalid("target_replicas")),
            WarmPoolV2StoreError::Invalid("target_replicas")
        ));
        let driver = mongodb::error::Error::custom(42_u64);
        let WarmPoolV2StoreError::Mongo(mapped) = PoolReadError::Mongo(driver).into() else {
            panic!("expected the original MongoDB error");
        };
        assert_eq!(mapped.get_custom::<u64>(), Some(&42));
    }

    #[test]
    fn only_a_conflict_has_a_conflict_reason() {
        const LOST: &str = "surplus_cas_lost";
        for reason in [LOST, "revision", ""] {
            let conflict = WarmPoolV2StoreError::Conflict(reason);
            assert_eq!(conflict.conflict_reason(), Some(reason));
        }
        for other in [
            WarmPoolV2StoreError::Invalid(LOST),
            WarmPoolV2StoreError::NotFound,
            WarmPoolV2StoreError::NotWritable {
                status: WarmPoolStatus::Draining,
            },
            WarmPoolV2StoreError::StaleFence,
            WarmPoolV2StoreError::Superseded,
            WarmPoolTransitionError::TerminalTombstoneImmutable.into(),
            CandidatePromotionError::NoActiveCandidate.into(),
            WriterError::Missing.into(),
            WarmPoolV2StoreError::Unavailable(LOST.into()),
            mongodb::error::Error::custom(LOST).into(),
        ] {
            assert_eq!(other.conflict_reason(), None, "{other}");
        }
    }
}
