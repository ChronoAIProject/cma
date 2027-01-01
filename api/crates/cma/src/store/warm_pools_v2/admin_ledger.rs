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

// formal: blocked — Write the receipt of an accepted operator request. | mongodb::ClientSession | fixed fields; the row of a new selection and of the pool it disables are stored as given | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
pub(super) async fn insert_admin_claim_in_session(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    id_doc: &Document,
    req: &AdminPoolWriteRequest,
    fingerprint: &[u8; 32],
    digest_hex: &str,
    selected: Option<&super::WarmPoolTargetDoc>,
    disabled: Option<&super::types::DisabledWarmPool>,
) -> Result<(), WarmPoolV2StoreError> {
    let mut claim = accepted_admin_receipt_doc(id_doc, req, fingerprint, digest_hex);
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

// formal: no decision — Render the original accepted receipt fields in order.
fn accepted_admin_receipt_doc(
    id_doc: &Document,
    req: &AdminPoolWriteRequest,
    fingerprint: &[u8; 32],
    digest_hex: &str,
) -> Document {
    doc! {
        "_id": id_doc.clone(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "claim_id": &req.op_id,
        "fingerprint": Binary {
            subtype: BinarySubtype::Generic,
            bytes: fingerprint.to_vec(),
        },
        "payload_digest": digest_hex,
        "outcome": Bson::Null,
        "recovery_required": false,
        "expires_at": Bson::Null,
        "pool_id": &req.pool_id,
        "admin_state": "accepted",
        "created_at_ms": req.now_ms,
    }
}

// formal: blocked — Store the outcome of an operator request once. | mongodb::ClientSession | the filter takes only a receipt without an outcome, so the first outcome stays | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
pub(super) async fn settle_admin_idempotency_in_session(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    key: &AdminOpSettlementKey,
    outcome: &AdminSettledOutcome,
    now_ms: i64,
    superseded_by: Option<&str>,
) -> Result<(), WarmPoolV2StoreError> {
    let id_doc = operation_claim_id(&key.subject, &key.route, &key.idempotency_key);
    let settled = settled_admin_receipt_doc(outcome, now_ms, superseded_by)?;
    operation_claims
        .update_one(
            doc! { "_id":id_doc, "outcome":Bson::Null },
            doc! {"$set":settled},
        )
        .session(tx)
        .await?;
    Ok(())
}

// formal: blocked — Preserve the storage representation of the settled response and expiry. | serde_json and BSON | The original saturated one-day retention and supplied supersession key are rendered as stored. | store::warm_pools_v2::admin_ledger::tests::settled_receipt_keeps_its_bytes_and_saturated_expiry
fn settled_admin_receipt_doc(
    outcome: &AdminSettledOutcome,
    now_ms: i64,
    superseded_by: Option<&str>,
) -> Result<Document, WarmPoolV2StoreError> {
    let bytes = serde_json::to_vec(outcome)
        .map_err(|_| WarmPoolV2StoreError::Invalid("settled_outcome_json"))?;
    let expires_at = DateTime::from_millis(now_ms.saturating_add(ADMIN_OUTCOME_RETENTION_MS));
    let mut settled = doc! {
        "outcome": Binary { subtype: BinarySubtype::Generic, bytes },
        "admin_state":"settled",
        "expires_at":expires_at,
    };
    if let Some(op) = superseded_by {
        settled.insert("superseded_by", op);
    }
    Ok(settled)
}

// formal: blocked — Name the receipt of a request by its subject, its route and the hash of its key. | sha2 through layer2_core::operation_keys | each of the three names is part of the ID | store::warm_pools_v2::admin_ledger::tests::every_name_of_a_request_is_part_of_its_receipt_id
pub(super) fn operation_claim_id(subject: &str, route: &str, idempotency_key: &str) -> Document {
    let scope_key = DeterministicKeyTree::ingress_scope_key(subject, route, idempotency_key);
    doc! {
        "subject": subject,
        "operation": route,
        "key": scope_key,
    }
}

// formal: blocked — Hash the content of an operator request, so that the same key with another content is refused. | serde_json and sha2 | exhaustive match over the kinds; every field of a kind is part of the hash | store::warm_pools_v2::admin_ledger::tests::every_field_of_an_operator_request_changes_its_digest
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
    };
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|_| WarmPoolV2StoreError::Invalid("admin_payload_json"))?;
    Ok(ingress_payload_digest(&bytes))
}

// formal: blocked — Read the 64 digits of a hash as 32 bytes. | u8::from_str_radix and std::str::from_utf8 | every other length and every other character is an error | store::warm_pools_v2::admin_ledger::tests::only_64_digits_are_read_as_a_hash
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

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::warm_pool::WarmPoolLane;

    fn request(pool: &str, kind: AdminPoolWriteKind) -> AdminPoolWriteRequest {
        AdminPoolWriteRequest {
            subject: "subject".into(),
            route: "route".into(),
            idempotency_key: Some("key".into()),
            pool_id: pool.into(),
            payload_digest_override: None,
            op_id: "op".into(),
            owner_member: "member".into(),
            kind,
            expected_revision: None,
            configuration: None,
            now_ms: 1,
        }
    }

    #[test]
    fn accepted_receipt_preserves_wire_fields_and_fingerprint_subtype() {
        let req = request("pool-1", AdminPoolWriteKind::Reconcile);
        let id = doc! {"subject": "subject", "operation": "route", "key": "scoped-key"};
        let fingerprint = [7_u8; 32];
        let stored = accepted_admin_receipt_doc(&id, &req, &fingerprint, "digest");
        let expected = doc! {
            "_id": id,
            "document_schema_version": 1_i64,
            "claim_id": "op",
            "fingerprint": Binary { subtype: BinarySubtype::Generic, bytes: vec![7; 32] },
            "payload_digest": "digest",
            "outcome": Bson::Null,
            "recovery_required": false,
            "expires_at": Bson::Null,
            "pool_id": "pool-1",
            "admin_state": "accepted",
            "created_at_ms": 1_i64,
        };
        assert_eq!(stored.to_vec().unwrap(), expected.to_vec().unwrap());
    }

    #[test]
    fn settled_receipt_keeps_its_bytes_and_saturated_expiry() {
        let outcome = AdminSettledOutcome {
            pool_id: "pool-1".into(),
            status_code: 202,
            status: layer2_core::warm_pool::WarmPoolStatus::Active,
            target_replicas: 3,
            settled_at_ms: 10,
        };
        let base = settled_admin_receipt_doc(&outcome, 10, None).unwrap();
        let expected = doc! {
            "outcome": Binary {
                subtype: BinarySubtype::Generic,
                bytes: br#"{"pool_id":"pool-1","status_code":202,"status":"active","target_replicas":3,"settled_at_ms":10}"#.to_vec(),
            },
            "admin_state": "settled",
            "expires_at": DateTime::from_millis(86_400_010),
        };
        assert_eq!(base.to_vec().unwrap(), expected.to_vec().unwrap());

        let stored = settled_admin_receipt_doc(&outcome, i64::MAX - 1, Some("next-op")).unwrap();
        assert_eq!(
            stored
                .get_datetime("expires_at")
                .unwrap()
                .timestamp_millis(),
            i64::MAX
        );
        assert_eq!(stored.get_str("superseded_by").unwrap(), "next-op");
        assert_eq!(stored.get("outcome"), expected.get("outcome"));
    }

    #[test]
    fn every_field_of_an_operator_request_changes_its_digest() {
        let create = |image: &str, lane, target_replicas, profile: &str| {
            request(
                "pool-1",
                AdminPoolWriteKind::Create {
                    image: image.into(),
                    lane,
                    target_replicas,
                    isolation_profile_sha256: profile.into(),
                },
            )
        };
        let resize =
            |pool, target_replicas| request(pool, AdminPoolWriteKind::Resize { target_replicas });
        let requests = [
            create("image-1", WarmPoolLane::Agent, 2, "profile-1"),
            create("image-2", WarmPoolLane::Agent, 2, "profile-1"),
            create("image-1", WarmPoolLane::Machine, 2, "profile-1"),
            create("image-1", WarmPoolLane::Agent, 3, "profile-1"),
            create("image-1", WarmPoolLane::Agent, 2, "profile-2"),
            resize("pool-1", 2),
            resize("pool-1", 3),
            resize("pool-2", 2),
            request("pool-1", AdminPoolWriteKind::Reconcile),
            request("pool-2", AdminPoolWriteKind::Reconcile),
        ];
        let digests: Vec<_> = requests
            .iter()
            .map(|request| admin_payload_digest(request).unwrap())
            .collect();
        for (row, digest) in digests.iter().enumerate() {
            assert_eq!(digest, &admin_payload_digest(&requests[row]).unwrap());
            assert!(hex_to_32_bytes(digest).is_ok());
            assert!(!digests[..row].contains(digest), "request {row}");
        }
    }

    #[test]
    fn every_name_of_a_request_is_part_of_its_receipt_id() {
        let base = operation_claim_id("subject", "route", "key");
        assert_eq!(base, operation_claim_id("subject", "route", "key"));
        for other in [
            operation_claim_id("subject-2", "route", "key"),
            operation_claim_id("subject", "route-2", "key"),
            operation_claim_id("subject", "route", "key-2"),
        ] {
            assert_ne!(base, other);
        }
    }

    #[test]
    fn only_64_digits_are_read_as_a_hash() {
        let digits: String = (0..32_u8)
            .map(|byte| format!("{:02x}", byte * 8 + 7))
            .collect();
        let bytes = hex_to_32_bytes(&digits).unwrap();
        for (place, byte) in bytes.iter().enumerate() {
            assert_eq!(usize::from(*byte), place * 8 + 7);
        }
        assert_eq!(hex_to_32_bytes(&digits.to_uppercase()).unwrap(), bytes);
        for wrong in [
            String::new(),
            digits[..62].to_owned(),
            format!("{digits}00"),
            format!("g{}", &digits[1..]),
            format!("{}é", &digits[..62]),
        ] {
            assert!(hex_to_32_bytes(&wrong).is_err(), "{wrong}");
        }
    }
}
