//! Stored warm pool targets and Configure receipt snapshots share this codec.
use super::*;

pub(crate) fn encode_target(row: &WarmPoolTargetDoc) -> Result<Document, WarmPoolV2StoreError> {
    row.target
        .validate()
        .map_err(|_| WarmPoolV2StoreError::Invalid("warm_pool_target"))?;
    if row.image.trim().is_empty() {
        return Err(WarmPoolV2StoreError::Invalid("image"));
    }
    let op_lease = match &row.target.op_lease {
        Some(lease) => Bson::Document(encode_op_lease(lease)?),
        None => Bson::Null,
    };
    let last_op_fence = row
        .last_op_fence
        .max(row.target.op_lease.as_ref().map_or(0, |l| l.op_fence));
    let mut doc = doc! {
        "_id": &row.target.pool_id,
        "shard_id": i64::from(row.target.shard_id),
        "lane_machine": row.target.lane_machine,
        "mode": row.target.mode.as_str(),
        "status": row.target.status.as_str(),
        "image": &row.image,
        "isolation_profile_sha256": &row.target.isolation_profile_sha256,
        "active_claims": signed_u64(row.target.active_claims, "active_claims")?,
        "target_replicas": i64::from(row.target.target_replicas),
        "operator_replicas": row.target.operator_replicas.map(|v| Bson::Int64(i64::from(v))).unwrap_or(Bson::Null),
        "release_seq": signed_u64(row.target.release_seq, "release_seq")?,
        "retire_eligible_after_ms": row.target.retire_eligible_after_ms.map(Bson::Int64).unwrap_or(Bson::Null),
        "last_detached_at_ms": row.target.last_detached_at_ms,
        "idle_ttl_ms": row.target.idle_ttl_ms.map(Bson::Int64).unwrap_or(Bson::Null),
        "op_lease": op_lease,
        "revision": signed_u64(row.revision.max(1), "revision")?,
        "last_op_fence": signed_u64(last_op_fence, "last_op_fence")?,
        "reconcile_requested": row.reconcile_requested,
        "observed_ready_replicas": i64::from(row.observed_ready_replicas),
        "observed_spec_replicas": i64::from(row.observed_spec_replicas),
        "last_reconciled_at_ms": row.last_reconciled_at_ms.map(Bson::Int64).unwrap_or(Bson::Null),
        "last_error": row.last_error.as_deref().map(Bson::from).unwrap_or(Bson::Null),
        "created_at_ms": row.created_at_ms,
        "updated_at_ms": row.updated_at_ms,
    };
    if let Some(slots) = row.prepared_slots {
        doc.insert("prepared_slots", i64::from(slots));
    }
    if let Some(config) = &row.configuration {
        doc.insert("configuration", encode_serde(config, "configuration")?);
    }
    if let Some(binding) = &row.binding {
        doc.insert("binding", encode_serde(binding, "binding")?);
    }
    if let Some(pending) = &row.pending_admin_settlement {
        doc.insert(
            "pending_admin_settlement",
            encode_serde(pending, "pending_admin_settlement")?,
        );
    }
    Ok(doc)
}

pub(in crate::store::warm_pools_v2) fn read_prepared_slots(
    raw: &Document,
) -> Result<Option<u8>, WarmPoolV2StoreError> {
    read_opt_i64(raw, "prepared_slots")?
        .map(|value| match value {
            0..=2 => Ok(value as u8),
            _ => Err(WarmPoolV2StoreError::Invalid("prepared_slots")),
        })
        .transpose()
}

pub(crate) fn decode_target(raw: &Document) -> Result<WarmPoolTargetDoc, WarmPoolV2StoreError> {
    let op_lease = decode_op_lease(raw)?;
    let lease_fence = op_lease.as_ref().map_or(0, |l| l.op_fence);
    let target = WarmPoolTarget {
        pool_id: read_str(raw, "_id")?.to_owned(),
        shard_id: read_u16(raw, "shard_id")?,
        lane_machine: raw
            .get_bool("lane_machine")
            .map_err(|_| WarmPoolV2StoreError::Invalid("lane_machine"))?,
        mode: parse_mode(read_str(raw, "mode")?)?,
        status: parse_status(read_str(raw, "status")?)?,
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
        .map_err(|_| WarmPoolV2StoreError::Invalid("warm_pool_target"))?;
    let image = read_str(raw, "image")?.to_owned();
    if image.trim().is_empty() {
        return Err(WarmPoolV2StoreError::Invalid("image"));
    }
    let revision = read_opt_i64(raw, "revision")?
        .map(|v| u64::try_from(v).map_err(|_| WarmPoolV2StoreError::Invalid("revision")))
        .transpose()?
        .unwrap_or(1);
    let stored_last_fence = read_opt_i64(raw, "last_op_fence")?
        .map(|v| u64::try_from(v).map_err(|_| WarmPoolV2StoreError::Invalid("last_op_fence")))
        .transpose()?
        .unwrap_or(0);
    Ok(WarmPoolTargetDoc {
        prepared_slots: read_prepared_slots(raw)?,
        target,
        image,
        configuration: decode_opt_serde(raw, "configuration")?,
        binding: decode_opt_serde(raw, "binding")?,
        revision,
        last_op_fence: stored_last_fence.max(lease_fence),
        reconcile_requested: raw.get_bool("reconcile_requested").unwrap_or(false),
        pending_admin_settlement: decode_opt_serde(raw, "pending_admin_settlement")?,
        observed_ready_replicas: read_opt_u32(raw, "observed_ready_replicas")?.unwrap_or(0),
        observed_spec_replicas: read_opt_u32(raw, "observed_spec_replicas")?.unwrap_or(0),
        last_reconciled_at_ms: read_opt_i64(raw, "last_reconciled_at_ms")?,
        last_error: read_opt_str(raw, "last_error")?,
        created_at_ms: read_opt_i64(raw, "created_at_ms")?.unwrap_or(0),
        updated_at_ms: read_opt_i64(raw, "updated_at_ms")?.unwrap_or(0),
    })
}
