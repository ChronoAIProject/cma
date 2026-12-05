//! Helpers for 3-state admin idempotency ledger rows stored in `operation_claims`.

use layer2_core::{
    operation_keys::{ingress_payload_digest, DeterministicKeyTree},
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{PoolOpKind, PoolOpLease},
};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document},
    ClientSession, Collection,
};

use super::{
    documents::{encode_preempt_lease_template, AdminSettledOutcome},
    AdminOpSettlementKey, AdminPoolWriteKind, AdminPoolWriteRequest, WarmPoolV2StoreError,
};

pub(super) const ADMIN_OUTCOME_RETENTION_MS: i64 = 86_400_000;

pub(super) async fn settle_admin_idempotency_in_session(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    key: &AdminOpSettlementKey,
    outcome: &AdminSettledOutcome,
    now_ms: i64,
) -> Result<(), WarmPoolV2StoreError> {
    let id_doc = operation_claim_id(&key.subject, &key.route, &key.idempotency_key);
    let bytes = serde_json::to_vec(outcome)
        .map_err(|_| WarmPoolV2StoreError::Invalid("settled_outcome_json"))?;
    let expires_at = DateTime::from_millis(now_ms.saturating_add(ADMIN_OUTCOME_RETENTION_MS));
    let _ = operation_claims
        .update_one(
            doc! {
                "_id": id_doc,
                "outcome": Bson::Null,
            },
            doc! {
                "$set": {
                    "outcome": Binary {
                        subtype: BinarySubtype::Generic,
                        bytes,
                    },
                    "admin_state": "settled",
                    "expires_at": expires_at,
                }
            },
        )
        .session(tx)
        .await?;
    Ok(())
}

pub(super) fn operation_claim_id(subject: &str, route: &str, idempotency_key: &str) -> Document {
    let scope_key = DeterministicKeyTree::ingress_scope_key(subject, route, idempotency_key);
    doc! {
        "subject": subject,
        "operation": route,
        "key": scope_key,
    }
}

pub(super) fn admin_payload_digest(
    req: &AdminPoolWriteRequest,
) -> Result<String, WarmPoolV2StoreError> {
    let canonical = match &req.kind {
        AdminPoolWriteKind::CreateOrUpdate {
            image,
            lane,
            target_replicas,
            isolation_profile_sha256,
        } => serde_json::json!({
            "kind": "create_or_update",
            "pool_id": req.pool_id,
            "image": image,
            "lane": lane.as_str(),
            "target_replicas": target_replicas,
            "isolation_profile_sha256": isolation_profile_sha256,
        }),
        AdminPoolWriteKind::Resize { target_replicas } => serde_json::json!({
            "kind": "resize",
            "pool_id": req.pool_id,
            "target_replicas": target_replicas,
        }),
        AdminPoolWriteKind::Delete => serde_json::json!({
            "kind": "delete",
            "pool_id": req.pool_id,
        }),
    };
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|_| WarmPoolV2StoreError::Invalid("admin_payload_json"))?;
    Ok(ingress_payload_digest(&bytes))
}

pub(super) fn make_admin_lease_template(
    op_id: &str,
    op_kind: PoolOpKind,
    owner_member: &str,
    now_ms: i64,
) -> Result<Document, WarmPoolV2StoreError> {
    let lease_ms = i64::try_from(PoolOpLease::LEASE_DURATION.as_millis())
        .map_err(|_| WarmPoolV2StoreError::Invalid("lease_duration"))?;
    let budget_ms = i64::try_from(op_kind.hard_deadline().as_millis())
        .map_err(|_| WarmPoolV2StoreError::Invalid("op_deadline"))?;
    encode_preempt_lease_template(
        op_id,
        op_kind,
        owner_member,
        None,
        now_ms.saturating_add(lease_ms),
        now_ms.saturating_add(budget_ms),
        OpExecPhase::Executing,
    )
}

pub(super) fn hex_to_32_bytes(hex: &str) -> Result<[u8; 32], WarmPoolV2StoreError> {
    if hex.len() != 64 {
        return Err(WarmPoolV2StoreError::Invalid("payload_digest_len"));
    }
    let mut out = [0_u8; 32];
    for (idx, chunk) in hex.as_bytes().chunks_exact(2).enumerate() {
        let s = std::str::from_utf8(chunk)
            .map_err(|_| WarmPoolV2StoreError::Invalid("payload_digest_utf8"))?;
        out[idx] = u8::from_str_radix(s, 16)
            .map_err(|_| WarmPoolV2StoreError::Invalid("payload_digest_hex"))?;
    }
    Ok(out)
}
