//! Strict BSON document codecs for `lane_releases`, `warm_pool_targets_v2`, and `pool_claim_leases`.
//!
//! Every numeric counter, shard, sequence, fence, and timestamp is encoded explicitly
//! as `i64` (`Bson::Int64`) so writes strictly satisfy the MongoDB `$jsonSchema`
//! validators installed by `cma-service-migrations::warm_pool_v2`.

use layer2_core::{
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{
        LaneCandidateRelease, LaneRelease, LaneReleaseStatus, PoolClaimLease, PoolOpKind,
        PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
        LANE_RELEASE_ACTIVE_STATUS,
    },
};
use layer3_adapter::agent_sandbox::{NativePoolBinding, NativePoolConfiguration};
use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

use super::{AdminOpSettlementKey, WarmPoolV2StoreError};

/// Links an in-flight pool operation lease back to its pending `operation_claims` row
/// so the reconciler settles the exact admin idempotency record on convergence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PendingAdminSettlement {
    pub op_id: String,
    pub key: AdminOpSettlementKey,
}

/// Durable representation of a `warm_pool_targets_v2` row with reconciler observation fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WarmPoolTargetDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared_slots: Option<u8>,
    pub target: WarmPoolTarget,
    pub image: String,
    pub configuration: Option<NativePoolConfiguration>,
    pub binding: Option<NativePoolBinding>,
    pub revision: u64,
    pub last_op_fence: u64,
    #[serde(default)]
    pub reconcile_requested: bool,
    pub pending_admin_settlement: Option<PendingAdminSettlement>,
    pub observed_ready_replicas: u32,
    pub observed_spec_replicas: u32,
    pub last_reconciled_at_ms: Option<i64>,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Durable representation of a `lane_releases` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LaneReleaseDoc {
    pub release: LaneRelease,
    pub candidate_target_replicas: Option<u32>,
    pub updated_at_ms: i64,
}

/// Durable representation of a `pool_claim_leases` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PoolClaimLeaseDoc {
    pub lease: PoolClaimLease,
}

/// Settled response receipt stored in `operation_claims.outcome` for admin warm-pool ops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AdminSettledOutcome {
    pub pool_id: String,
    pub status_code: u16,
    pub status: WarmPoolStatus,
    pub target_replicas: u32,
    pub settled_at_ms: i64,
}

pub(super) fn signed_u64(value: u64, field: &'static str) -> Result<i64, WarmPoolV2StoreError> {
    i64::try_from(value).map_err(|_| WarmPoolV2StoreError::Invalid(field))
}

pub(super) fn read_i64(doc: &Document, field: &'static str) -> Result<i64, WarmPoolV2StoreError> {
    match doc.get(field) {
        Some(Bson::Int64(v)) => Ok(*v),
        Some(Bson::Int32(v)) => Ok(i64::from(*v)),
        _ => Err(WarmPoolV2StoreError::Invalid(field)),
    }
}

pub(super) fn read_opt_i64(
    doc: &Document,
    field: &'static str,
) -> Result<Option<i64>, WarmPoolV2StoreError> {
    match doc.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Int64(v)) => Ok(Some(*v)),
        Some(Bson::Int32(v)) => Ok(Some(i64::from(*v))),
        _ => Err(WarmPoolV2StoreError::Invalid(field)),
    }
}

pub(super) fn read_u64(doc: &Document, field: &'static str) -> Result<u64, WarmPoolV2StoreError> {
    u64::try_from(read_i64(doc, field)?).map_err(|_| WarmPoolV2StoreError::Invalid(field))
}

pub(super) fn read_u32(doc: &Document, field: &'static str) -> Result<u32, WarmPoolV2StoreError> {
    u32::try_from(read_i64(doc, field)?).map_err(|_| WarmPoolV2StoreError::Invalid(field))
}

pub(super) fn read_opt_u32(
    doc: &Document,
    field: &'static str,
) -> Result<Option<u32>, WarmPoolV2StoreError> {
    read_opt_i64(doc, field)?
        .map(|v| u32::try_from(v).map_err(|_| WarmPoolV2StoreError::Invalid(field)))
        .transpose()
}

pub(super) fn read_u16(doc: &Document, field: &'static str) -> Result<u16, WarmPoolV2StoreError> {
    u16::try_from(read_i64(doc, field)?).map_err(|_| WarmPoolV2StoreError::Invalid(field))
}

pub(super) fn read_str<'a>(
    doc: &'a Document,
    field: &'static str,
) -> Result<&'a str, WarmPoolV2StoreError> {
    doc.get_str(field)
        .map_err(|_| WarmPoolV2StoreError::Invalid(field))
}

pub(super) fn read_opt_str(
    doc: &Document,
    field: &'static str,
) -> Result<Option<String>, WarmPoolV2StoreError> {
    match doc.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::String(s)) => Ok(Some(s.clone())),
        _ => Err(WarmPoolV2StoreError::Invalid(field)),
    }
}

pub(super) fn parse_lane(raw: &str) -> Result<WarmPoolLane, WarmPoolV2StoreError> {
    match raw {
        "agent" => Ok(WarmPoolLane::Agent),
        "machine" => Ok(WarmPoolLane::Machine),
        _ => Err(WarmPoolV2StoreError::Invalid("lane")),
    }
}

pub(super) fn parse_mode(raw: &str) -> Result<WarmPoolMode, WarmPoolV2StoreError> {
    match raw {
        "lane_default" => Ok(WarmPoolMode::LaneDefault),
        "operator_custom" => Ok(WarmPoolMode::OperatorCustom),
        "on_demand_cold" => Ok(WarmPoolMode::OnDemandCold),
        _ => Err(WarmPoolV2StoreError::Invalid("mode")),
    }
}

pub(super) fn parse_status(raw: &str) -> Result<WarmPoolStatus, WarmPoolV2StoreError> {
    match raw {
        "preparing" => Ok(WarmPoolStatus::Preparing),
        "active" => Ok(WarmPoolStatus::Active),
        "draining" => Ok(WarmPoolStatus::Draining),
        "removing" => Ok(WarmPoolStatus::Removing),
        "retired" => Ok(WarmPoolStatus::Retired),
        _ => Err(WarmPoolV2StoreError::Invalid("status")),
    }
}

pub(super) fn encode_op_lease(lease: &PoolOpLease) -> Result<Document, WarmPoolV2StoreError> {
    let mut doc = doc! {
        "op_id": &lease.op_id,
        "op_kind": op_kind_str(lease.op_kind),
        "op_fence": signed_u64(lease.op_fence, "op_fence")?,
        "owner_member": &lease.owner_member,
        "lease_until_ms": lease.lease_until_ms,
        "deadline_at_ms": lease.deadline_at_ms,
        "phase": op_phase_str(lease.phase),
    };
    if lease.originating_fence() != lease.op_fence {
        doc.insert(
            "admitted_fence",
            signed_u64(lease.originating_fence(), "admitted_fence")?,
        );
    }
    Ok(doc)
}

/// Build an `op_lease` payload for `guarded::preempt_with_fence` (which fills `op_fence`).
pub(super) fn encode_preempt_lease_template(
    op_id: &str,
    op_kind: PoolOpKind,
    owner_member: &str,
    admitted_fence: Option<u64>,
    lease_until_ms: i64,
    deadline_at_ms: i64,
    phase: OpExecPhase,
) -> Result<Document, WarmPoolV2StoreError> {
    let mut doc = doc! {
        "op_id": op_id,
        "op_kind": op_kind_str(op_kind),
        "owner_member": owner_member,
        "lease_until_ms": lease_until_ms,
        "deadline_at_ms": deadline_at_ms,
        "phase": op_phase_str(phase),
    };
    if let Some(fence) = admitted_fence {
        doc.insert("admitted_fence", signed_u64(fence, "admitted_fence")?);
    }
    Ok(doc)
}

pub(super) fn decode_op_lease(doc: &Document) -> Result<Option<PoolOpLease>, WarmPoolV2StoreError> {
    match doc.get("op_lease") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(raw)) => {
            let lease: PoolOpLease = mongodb::bson::deserialize_from_document(raw.clone())
                .map_err(|_| WarmPoolV2StoreError::Invalid("op_lease"))?;
            Ok(Some(lease))
        }
        _ => Err(WarmPoolV2StoreError::Invalid("op_lease")),
    }
}

pub(super) fn encode_candidate(
    candidate: &LaneCandidateRelease,
    target_replicas: Option<u32>,
) -> Result<Document, WarmPoolV2StoreError> {
    candidate
        .validate()
        .map_err(|_| WarmPoolV2StoreError::Invalid("candidate"))?;
    let mut doc = doc! {
        "pool_id": &candidate.pool_id,
        "target_image": &candidate.target_image,
        "release_seq": signed_u64(candidate.release_seq, "candidate.release_seq")?,
        "registered_at_ms": candidate.registered_at_ms,
        "deadline_at_ms": candidate.deadline_at_ms,
    };
    if let Some(replicas) = target_replicas {
        doc.insert("target_replicas", i64::from(replicas));
    }
    Ok(doc)
}

pub(super) fn encode_lane_release(doc: &LaneReleaseDoc) -> Result<Document, WarmPoolV2StoreError> {
    doc.release
        .validate()
        .map_err(|_| WarmPoolV2StoreError::Invalid("lane_release"))?;
    let candidate = match &doc.release.candidate {
        Some(c) => Bson::Document(encode_candidate(c, doc.candidate_target_replicas)?),
        None => Bson::Null,
    };
    let op_lease = match &doc.release.op_lease {
        Some(lease) => Bson::Document(encode_op_lease(lease)?),
        None => Bson::Null,
    };
    Ok(doc! {
        "_id": doc.release.lane.as_str(),
        "status": LANE_RELEASE_ACTIVE_STATUS,
        "shard_id": i64::from(doc.release.shard_id),
        "release_seq": signed_u64(doc.release.release_seq, "release_seq")?,
        "active_image": doc.release.active_image.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        "active_default_pool_id": doc.release.active_default_pool_id.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        "active_operator_replicas": doc.release.active_operator_replicas.map(|v| Bson::Int64(i64::from(v))).unwrap_or(Bson::Null),
        "candidate": candidate,
        "op_lease": op_lease,
        "updated_at_ms": doc.updated_at_ms,
    })
}

pub(super) fn decode_lane_release(raw: &Document) -> Result<LaneReleaseDoc, WarmPoolV2StoreError> {
    let lane = parse_lane(read_str(raw, "_id")?)?;
    if read_str(raw, "status")? != LANE_RELEASE_ACTIVE_STATUS {
        return Err(WarmPoolV2StoreError::Invalid("lane_release.status"));
    }
    let (candidate, candidate_target_replicas) = match raw.get("candidate") {
        None | Some(Bson::Null) => (None, None),
        Some(Bson::Document(c)) => {
            let parsed = LaneCandidateRelease {
                pool_id: read_str(c, "pool_id")?.to_owned(),
                target_image: read_str(c, "target_image")?.to_owned(),
                release_seq: read_u64(c, "release_seq")?,
                registered_at_ms: read_i64(c, "registered_at_ms")?,
                deadline_at_ms: read_i64(c, "deadline_at_ms")?,
            };
            parsed
                .validate()
                .map_err(|_| WarmPoolV2StoreError::Invalid("candidate"))?;
            (Some(parsed), read_opt_u32(c, "target_replicas")?)
        }
        _ => return Err(WarmPoolV2StoreError::Invalid("candidate")),
    };
    let release = LaneRelease {
        lane,
        status: LaneReleaseStatus::Active,
        shard_id: read_u16(raw, "shard_id")?,
        release_seq: read_u64(raw, "release_seq")?,
        active_image: read_opt_str(raw, "active_image")?,
        active_default_pool_id: read_opt_str(raw, "active_default_pool_id")?,
        active_operator_replicas: read_opt_u32(raw, "active_operator_replicas")?,
        candidate,
        op_lease: decode_op_lease(raw)?,
    };
    release
        .validate()
        .map_err(|_| WarmPoolV2StoreError::Invalid("lane_release"))?;
    Ok(LaneReleaseDoc {
        release,
        candidate_target_replicas,
        updated_at_ms: read_opt_i64(raw, "updated_at_ms")?.unwrap_or(0),
    })
}

pub(super) fn next_revision(revision: u64) -> Result<i64, WarmPoolV2StoreError> {
    signed_u64(revision, "revision")?
        .checked_add(1)
        .ok_or(WarmPoolV2StoreError::Invalid("revision"))
}

#[path = "target_document.rs"]
mod target_document;
pub(super) use target_document::read_prepared_slots;
pub(crate) use target_document::{decode_target, encode_target};

pub(super) fn encode_serde<T: Serialize>(
    value: &T,
    field: &'static str,
) -> Result<Document, WarmPoolV2StoreError> {
    mongodb::bson::serialize_to_document(value).map_err(|_| WarmPoolV2StoreError::Invalid(field))
}

pub(super) fn decode_opt_serde<T: serde::de::DeserializeOwned>(
    raw: &Document,
    field: &'static str,
) -> Result<Option<T>, WarmPoolV2StoreError> {
    match raw.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(doc)) => mongodb::bson::deserialize_from_document(doc.clone())
            .map(Some)
            .map_err(|_| WarmPoolV2StoreError::Invalid(field)),
        _ => Err(WarmPoolV2StoreError::Invalid(field)),
    }
}

pub(super) fn encode_claim_lease(lease: &PoolClaimLease) -> Result<Document, WarmPoolV2StoreError> {
    lease
        .validate()
        .map_err(|_| WarmPoolV2StoreError::Invalid("pool_claim_lease"))?;
    Ok(doc! {
        "_id": &lease.claim_key,
        "pool_id": &lease.pool_id,
        "sandbox_id": &lease.sandbox_id,
        "owner_id": &lease.owner_id,
        "claim_name": &lease.claim_name,
        "op_id": &lease.op_id,
        "op_fence": signed_u64(lease.op_fence, "op_fence")?,
        "created_at_ms": lease.created_at_ms,
    })
}

pub(super) fn decode_claim_lease(
    raw: &Document,
) -> Result<PoolClaimLeaseDoc, WarmPoolV2StoreError> {
    let lease = PoolClaimLease {
        claim_key: read_str(raw, "_id")?.to_owned(),
        pool_id: read_str(raw, "pool_id")?.to_owned(),
        sandbox_id: read_str(raw, "sandbox_id")?.to_owned(),
        owner_id: read_str(raw, "owner_id")?.to_owned(),
        claim_name: read_str(raw, "claim_name")?.to_owned(),
        op_id: read_str(raw, "op_id")?.to_owned(),
        op_fence: read_u64(raw, "op_fence")?,
        created_at_ms: read_i64(raw, "created_at_ms")?,
    };
    lease
        .validate()
        .map_err(|_| WarmPoolV2StoreError::Invalid("pool_claim_lease"))?;
    Ok(PoolClaimLeaseDoc { lease })
}

fn op_kind_str(kind: PoolOpKind) -> &'static str {
    match kind {
        PoolOpKind::PrepareCandidate => "prepare_candidate",
        PoolOpKind::PromoteCandidate => "promote_candidate",
        PoolOpKind::EnsureColdPool => "ensure_cold_pool",
        PoolOpKind::ResizePool => "resize_pool",
        PoolOpKind::DrainPool => "drain_pool",
        PoolOpKind::RetirePool => "retire_pool",
    }
}

fn op_phase_str(phase: OpExecPhase) -> &'static str {
    match phase {
        OpExecPhase::Executing => "executing",
        OpExecPhase::FencingRollback => "fencing_rollback",
    }
}
