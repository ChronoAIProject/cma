//! Helpers for 3-state admin idempotency ledger rows stored in `operation_claims`.

use layer2_core::operation_keys::{ingress_payload_digest, DeterministicKeyTree};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document},
    ClientSession, Collection,
};

use super::{
    documents::AdminSettledOutcome, AdminOpSettlementKey, AdminPoolWriteKind,
    AdminPoolWriteRequest, WarmPoolV2StoreError,
};
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;

pub(super) const ADMIN_OUTCOME_RETENTION_MS: i64 = 86_400_000;

pub(super) async fn insert_admin_claim_in_session(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    id_doc: &Document,
    req: &AdminPoolWriteRequest,
    fingerprint: &[u8; 32],
    digest_hex: &str,
    immediate_settled: Option<&AdminSettledOutcome>,
    selected: Option<&super::WarmPoolTargetDoc>,
    disabled: Option<&super::types::DisabledWarmPool>,
) -> Result<(), WarmPoolV2StoreError> {
    let (outcome_bson, admin_state, expires_at) = match immediate_settled {
        Some(settled) => {
            let bytes = serde_json::to_vec(settled)
                .map_err(|_| WarmPoolV2StoreError::Invalid("settled_outcome_json"))?;
            (
                Bson::Binary(Binary {
                    subtype: BinarySubtype::Generic,
                    bytes,
                }),
                "settled",
                Bson::DateTime(DateTime::from_millis(
                    req.now_ms.saturating_add(ADMIN_OUTCOME_RETENTION_MS),
                )),
            )
        }
        None => (Bson::Null, "accepted", Bson::Null),
    };
    let mut claim = doc! {
        "_id": id_doc.clone(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": &req.op_id,
        "fingerprint": Binary {
            subtype: BinarySubtype::Generic,
            bytes: fingerprint.to_vec(),
        },
        "payload_digest": digest_hex,
        "outcome": outcome_bson,
        "recovery_required": false,
        "expires_at": expires_at,
        "pool_id": &req.pool_id,
        "admin_state": admin_state,
        "created_at_ms": req.now_ms,
    };
    if let Some(row) = selected {
        claim.insert("selected_target", super::documents::encode_target(row)?);
        if let Some(old) = disabled {
            claim.insert(
                "disabled_pool",
                super::documents::encode_serde(old, "disabled_pool")?,
            );
        }
    }
    operation_claims.insert_one(claim).session(tx).await?;
    Ok(())
}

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
        AdminPoolWriteKind::Create {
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
        AdminPoolWriteKind::Reconcile => serde_json::json!({
            "kind": "reconcile",
            "pool_id": req.pool_id,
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
