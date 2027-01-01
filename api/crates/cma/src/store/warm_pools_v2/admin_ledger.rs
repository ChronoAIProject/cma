//! Helpers for 3-state admin idempotency ledger rows stored in `operation_claims`.

use cma_pools::{PoolAdminReceiptError, PoolAdminReceiptInput, PoolAdminSelectedReceipt};
use layer2_core::operation_keys::ingress_payload_digest;
#[cfg(test)]
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime};
use mongodb::{bson::Document, ClientSession, Collection};

use super::{
    documents::AdminSettledOutcome, AdminOpSettlementKey, AdminPoolWriteKind,
    AdminPoolWriteRequest, WarmPoolV2StoreError,
};
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;

impl From<PoolAdminReceiptError> for WarmPoolV2StoreError {
    // formal: no decision — Keep the original driver error or refusal field.
    fn from(error: PoolAdminReceiptError) -> Self {
        match error {
            PoolAdminReceiptError::Mongo(error) => Self::Mongo(error),
            PoolAdminReceiptError::Invalid(field) => Self::Invalid(field),
        }
    }
}

// formal: no decision — Forward the original request fields and schema version.
fn accepted_receipt_input<'a>(
    id: &'a Document,
    req: &'a AdminPoolWriteRequest,
    fingerprint: &'a [u8; 32],
    payload_digest: &'a str,
) -> PoolAdminReceiptInput<'a> {
    PoolAdminReceiptInput {
        id,
        schema_version: DOCUMENT_SCHEMA_VERSION,
        op_id: &req.op_id,
        fingerprint,
        payload_digest,
        pool_id: &req.pool_id,
        now_ms: req.now_ms,
    }
}

// formal: blocked — Encode the provider-specific accepted target and optional disabled pool before inserting the receipt. | mongodb::ClientSession, BSON and serde | cma_pools::pool_admin_receipt_selection chooses whether the disabled row belongs in the receipt and preserves both inputs. | store::warm_pools_v2::tests::release_admin_txn_tests::admin_idempotency_reuses_operation_claims_for_three_state_lifecycle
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
    let selection = cma_pools::pool_admin_receipt_selection(selected, disabled)
        .map(|(target, predecessor)| {
            Ok::<_, WarmPoolV2StoreError>(PoolAdminSelectedReceipt {
                target: super::documents::encode_target(target)?,
                disabled: predecessor
                    .map(|old| super::documents::encode_serde(old, "disabled_pool"))
                    .transpose()?,
            })
        })
        .transpose()?;
    Ok(cma_pools::insert_pool_admin_receipt(
        operation_claims,
        tx,
        accepted_receipt_input(id_doc, req, fingerprint, digest_hex),
        selection,
    )
    .await?)
}

// formal: no decision — Forward the actual stored settlement and same session to Pools.
pub(super) async fn settle_admin_idempotency_in_session(
    operation_claims: &Collection<Document>,
    tx: &mut ClientSession,
    key: &AdminOpSettlementKey,
    outcome: &AdminSettledOutcome,
    now_ms: i64,
    superseded_by: Option<&str>,
) -> Result<(), WarmPoolV2StoreError> {
    Ok(cma_pools::settle_pool_admin_receipt(
        operation_claims,
        tx,
        key,
        outcome,
        now_ms,
        superseded_by,
    )
    .await?)
}

// formal: no decision — Preserve all three request identity fields at the Pools boundary.
pub(super) fn operation_claim_id(subject: &str, route: &str, idempotency_key: &str) -> Document {
    cma_pools::pool_admin_receipt_id(subject, route, idempotency_key)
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

// formal: blocked — Decode 64 input bytes as 32 successive two-byte radix-16 fields. | u8::from_str_radix and std::str::from_utf8 | Reject the length first, then preserve the first UTF-8 or radix failure. The radix parser accepts a leading plus before a single digit. | store::warm_pools_v2::admin_ledger::tests::only_64_digits_are_read_as_a_hash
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
        let stored = cma_pools::encode_accepted_pool_admin_receipt(
            accepted_receipt_input(&id, &req, &fingerprint, "digest"),
            None,
        );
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
        let base = cma_pools::encode_settled_pool_admin_receipt(&outcome, 10, None).unwrap();
        let expected = doc! {
            "outcome": Binary {
                subtype: BinarySubtype::Generic,
                bytes: br#"{"pool_id":"pool-1","status_code":202,"status":"active","target_replicas":3,"settled_at_ms":10}"#.to_vec(),
            },
            "admin_state": "settled",
            "expires_at": DateTime::from_millis(86_400_010),
        };
        assert_eq!(base.to_vec().unwrap(), expected.to_vec().unwrap());

        let stored =
            cma_pools::encode_settled_pool_admin_receipt(&outcome, i64::MAX - 1, Some("next-op"))
                .unwrap();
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
        let mut plus_bytes = bytes;
        plus_bytes[0] = 10;
        assert_eq!(
            hex_to_32_bytes(&format!("+A{}", &digits[2..])).unwrap(),
            plus_bytes,
        );
        for (input, field) in [
            (digits[..62].to_owned(), "payload_digest_len"),
            (format!("0é{}", &digits[3..]), "payload_digest_utf8"),
            (format!("g{}", &digits[1..]), "payload_digest_hex"),
        ] {
            assert!(matches!(
                hex_to_32_bytes(&input),
                Err(WarmPoolV2StoreError::Invalid(actual)) if actual == field
            ));
        }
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
