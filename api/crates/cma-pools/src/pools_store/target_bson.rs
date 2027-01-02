//! BSON target records with the provider configuration and binding supplied by the caller.

use cma_types::nonblank;
use mongodb::bson::{doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use super::{
    op_lease_bson::{decode_pool_op_lease, encode_pool_op_lease},
    pool_bson_fields::{
        read_opt_i64, read_opt_str, read_opt_u32, read_opt_u64, read_str, read_u16, read_u32,
        read_u64,
    },
    pool_bson_fields_policy::pool_signed_bson_field,
    target_bson_policy::{
        pool_target_durable_fence, pool_target_mode_from_label, pool_target_read_revision,
        pool_target_status_from_label, pool_target_write_revision,
    },
};
use crate::warm_pool::{WarmPoolStatus, WarmPoolTarget};

pub use super::pool_bson_fields::PoolBsonFieldError as PoolTargetCodecError;

/// Coordinates to settle an admitted admin idempotency row in `operation_claims`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminOpSettlementKey {
    pub subject: String,
    pub route: String,
    pub idempotency_key: String,
    pub status_code: u16,
}

/// Links an in-flight pool operation lease back to its pending `operation_claims` row
/// so the reconciler settles the exact admin idempotency record on convergence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingAdminSettlement {
    pub op_id: String,
    pub key: AdminOpSettlementKey,
}

/// Durable representation of a `warm_pool_targets_v2` row with reconciler observation fields.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct WarmPoolTargetDoc<ProviderConfiguration, ProviderBinding> {
    pub target: WarmPoolTarget,
    pub image: String,
    pub configuration: Option<ProviderConfiguration>,
    pub binding: Option<ProviderBinding>,
    pub revision: u64,
    pub last_op_fence: u64,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub reconcile_requested: bool,
    pub pending_admin_settlement: Option<PendingAdminSettlement>,
    pub observed_ready_replicas: u32,
    pub observed_spec_replicas: u32,
    pub last_reconciled_at_ms: Option<i64>,
    pub last_error: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Settled response receipt stored in `operation_claims.outcome` for admin warm-pool ops.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AdminSettledOutcome {
    pub pool_id: String,
    pub status_code: u16,
    pub status: WarmPoolStatus,
    pub target_replicas: u32,
    pub settled_at_ms: i64,
}

// formal: blocked — Encode the validated target and its optional provider and settlement fields. | mongodb::bson::Document and serde::Serialize | WarmPoolTarget::validate, nonblank, pool_target_write_revision and pool_target_durable_fence decide the plain fields. | target_bson::target_bson_keeps_the_typed_receipts_and_legacy_defaults
pub fn encode_pool_target<C: Serialize, B: Serialize>(
    row: &WarmPoolTargetDoc<C, B>,
) -> Result<Document, PoolTargetCodecError> {
    row.target
        .validate()
        .map_err(|_| PoolTargetCodecError("warm_pool_target"))?;
    if !nonblank(&row.image) {
        return Err(PoolTargetCodecError("image"));
    }
    let op_lease = match &row.target.op_lease {
        Some(lease) => Bson::Document(
            encode_pool_op_lease(lease).map_err(|error| PoolTargetCodecError(error.0))?,
        ),
        None => Bson::Null,
    };
    let last_op_fence = pool_target_durable_fence(
        Some(row.last_op_fence),
        row.target.op_lease.as_ref().map(|lease| lease.op_fence),
    );
    let mut doc = doc! {
        "_id": &row.target.pool_id,
        "shard_id": i64::from(row.target.shard_id),
        "lane_machine": row.target.lane_machine,
        "mode": row.target.mode.as_str(),
        "status": row.target.status.as_str(),
        "image": &row.image,
        "isolation_profile_sha256": &row.target.isolation_profile_sha256,
        "active_claims": pool_signed_bson_field(row.target.active_claims, "active_claims")?,
        "target_replicas": i64::from(row.target.target_replicas),
        "operator_replicas": row.target.operator_replicas.map(|v| Bson::Int64(i64::from(v))).unwrap_or(Bson::Null),
        "release_seq": pool_signed_bson_field(row.target.release_seq, "release_seq")?,
        "retire_eligible_after_ms": row.target.retire_eligible_after_ms.map(Bson::Int64).unwrap_or(Bson::Null),
        "last_detached_at_ms": row.target.last_detached_at_ms,
        "idle_ttl_ms": row.target.idle_ttl_ms.map(Bson::Int64).unwrap_or(Bson::Null),
        "op_lease": op_lease,
        "revision": pool_target_write_revision(row.revision).ok_or(PoolTargetCodecError("revision"))?,
        "last_op_fence": pool_signed_bson_field(last_op_fence, "last_op_fence")?,
        "reconcile_requested": row.reconcile_requested,
        "observed_ready_replicas": i64::from(row.observed_ready_replicas),
        "observed_spec_replicas": i64::from(row.observed_spec_replicas),
        "last_reconciled_at_ms": row.last_reconciled_at_ms.map(Bson::Int64).unwrap_or(Bson::Null),
        "last_error": row.last_error.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        "created_at_ms": row.created_at_ms,
        "updated_at_ms": row.updated_at_ms,
    };
    if let Some(config) = &row.configuration {
        doc.insert(
            "configuration",
            encode_pool_bson_document(config, "configuration")?,
        );
    }
    if let Some(binding) = &row.binding {
        doc.insert("binding", encode_pool_bson_document(binding, "binding")?);
    }
    if let Some(pending) = &row.pending_admin_settlement {
        doc.insert(
            "pending_admin_settlement",
            encode_pool_bson_document(pending, "pending_admin_settlement")?,
        );
    }
    Ok(doc)
}

// formal: blocked — Decode the target, preserving the original error and default order. | mongodb::bson::Document and serde::Deserialize | The status, mode, history, fence, model and image rules check the observed fields. | target_bson::target_bson_keeps_the_typed_receipts_and_legacy_defaults
pub fn decode_pool_target<C: DeserializeOwned, B: DeserializeOwned>(
    raw: &Document,
) -> Result<WarmPoolTargetDoc<C, B>, PoolTargetCodecError> {
    let op_lease = decode_pool_op_lease(raw).map_err(|error| PoolTargetCodecError(error.0))?;
    let lease_fence = op_lease.as_ref().map(|lease| lease.op_fence);
    let target = WarmPoolTarget {
        pool_id: read_str(raw, "_id")?.to_owned(),
        shard_id: read_u16(raw, "shard_id")?,
        lane_machine: raw
            .get_bool("lane_machine")
            .map_err(|_| PoolTargetCodecError("lane_machine"))?,
        mode: pool_target_mode_from_label(read_str(raw, "mode")?)
            .ok_or(PoolTargetCodecError("mode"))?,
        status: pool_target_status_from_label(read_str(raw, "status")?)
            .ok_or(PoolTargetCodecError("status"))?,
        isolation_profile_sha256: read_str(raw, "isolation_profile_sha256")?.to_owned(),
        target_replicas: read_u32(raw, "target_replicas")?,
        operator_replicas: read_opt_u32(raw, "operator_replicas")?,
        active_claims: read_u64(raw, "active_claims")?,
        release_seq: read_u64(raw, "release_seq")?,
        retire_eligible_after_ms: read_opt_i64(raw, "retire_eligible_after_ms")?,
        last_detached_at_ms: read_opt_i64(raw, "last_detached_at_ms")?.unwrap_or(0),
        idle_ttl_ms: read_opt_i64(raw, "idle_ttl_ms")?,
        op_lease,
    };
    target
        .validate()
        .map_err(|_| PoolTargetCodecError("warm_pool_target"))?;
    let image = read_str(raw, "image")?.to_owned();
    if !nonblank(&image) {
        return Err(PoolTargetCodecError("image"));
    }
    let revision = pool_target_read_revision(read_opt_u64(raw, "revision")?);
    let stored_last_fence = read_opt_u64(raw, "last_op_fence")?;
    Ok(WarmPoolTargetDoc {
        target,
        image,
        configuration: decode_optional_pool_bson_document(raw, "configuration")?,
        binding: decode_optional_pool_bson_document(raw, "binding")?,
        revision,
        last_op_fence: pool_target_durable_fence(stored_last_fence, lease_fence),
        reconcile_requested: raw.get_bool("reconcile_requested").unwrap_or(false),
        pending_admin_settlement: decode_optional_pool_bson_document(
            raw,
            "pending_admin_settlement",
        )?,
        observed_ready_replicas: read_opt_u32(raw, "observed_ready_replicas")?.unwrap_or(0),
        observed_spec_replicas: read_opt_u32(raw, "observed_spec_replicas")?.unwrap_or(0),
        last_reconciled_at_ms: read_opt_i64(raw, "last_reconciled_at_ms")?,
        last_error: read_opt_str(raw, "last_error")?,
        created_at_ms: read_opt_i64(raw, "created_at_ms")?.unwrap_or(0),
        updated_at_ms: read_opt_i64(raw, "updated_at_ms")?.unwrap_or(0),
    })
}

// formal: blocked — Encode the actual supplied provider or settlement record. | mongodb::bson::Document and serde::Serialize | Return the unchanged serialized document or the requested failure field. | target_bson::optional_provider_bson_keeps_the_requested_field_and_typed_payload
pub fn encode_pool_bson_document<T: Serialize>(
    value: &T,
    field: &'static str,
) -> Result<Document, PoolTargetCodecError> {
    mongodb::bson::serialize_to_document(value).map_err(|_| PoolTargetCodecError(field))
}

// formal: blocked — Decode the actual optional record or reject a malformed field. | mongodb::bson::Bson and serde::Deserialize | Only documents go through the original decoder. | target_bson::optional_provider_bson_keeps_the_requested_field_and_typed_payload
pub fn decode_optional_pool_bson_document<T: DeserializeOwned>(
    raw: &Document,
    field: &'static str,
) -> Result<Option<T>, PoolTargetCodecError> {
    match raw.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(doc)) => mongodb::bson::deserialize_from_document(doc.clone())
            .map(Some)
            .map_err(|_| PoolTargetCodecError(field)),
        _ => Err(PoolTargetCodecError(field)),
    }
}
