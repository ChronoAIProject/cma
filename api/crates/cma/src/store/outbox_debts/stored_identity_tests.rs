//! A supplemental retirement credential debt keeps its original seal's
//! operation and fence under its own deterministic key, bound to the exact
//! newly discovered credential identity.

use super::*;
use crate::store::outbox_debts::CredentialTarget;
use layer2_core::{sandbox_shard_id, CompensationDebtKind, DeterministicKeyTree};
use mongodb::bson::{doc, Bson, Document};

const SANDBOX: &str = "sbx_se7_supplement";
const OWNER: &str = "fixture-owner";
const OP: &str = "fixture-owner-retirement";

/// The envelope the grace-time producer writes for one late provider key.
fn supplemental(key_id: &str) -> Document {
    let issuer = "a".repeat(64);
    let identity =
        doc! {"provider_identity": &issuer, "provider_key_id": key_id, "generation": 2_i64};
    let key = layer2_core::profiles::content_digest(&(
        "retirement-credential-supplement-v1",
        SANDBOX,
        OWNER,
        OP,
        2_i64,
        &identity,
    ))
    .unwrap();
    let target = CredentialTarget::Key {
        provider_identity: issuer,
        provider_key_id: key_id.into(),
    };
    doc! {
        "_id": &key, "debt_key": &key, "kind": CompensationDebtKind::CredentialRevoke.as_str(),
        "resource_kind": "sandbox", "resource_id": SANDBOX,
        "sandbox_id": SANDBOX, "owner_id": OWNER, "op_id": OP, "op_fence": 2_i64,
        "shard_id": i32::from(sandbox_shard_id(SANDBOX)), "source_guard": Bson::Null,
        "payload": {"targets": [mongodb::bson::serialize_to_bson(&target).unwrap()]},
        "retirement_credential_supplement": identity,
        "status": "pending", "created_at_ms": 1_i64, "next_attempt_at_ms": 1_i64,
        "attempts": 0_i64,
    }
}

fn rekey(row: &mut Document, key: &str) {
    row.insert("_id", key);
    row.insert("debt_key", key);
}

#[test]
fn supplemental_debt_is_verified_under_its_own_deterministic_key() {
    verify_stored_identity(&supplemental("fixture-late-key")).unwrap();
}

#[test]
fn supplemental_debt_refuses_another_identity_key_or_the_original_seal_key() {
    let mut moved = supplemental("fixture-late-key");
    let other = supplemental("fixture-other-key");
    rekey(&mut moved, other.get_str("_id").unwrap());
    assert!(matches!(
        verify_stored_identity(&moved),
        Err(WriterError::Invalid(_))
    ));

    let mut original = supplemental("fixture-late-key");
    let key = DeterministicKeyTree::new(SANDBOX, OP, 2)
        .compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    rekey(&mut original, &key);
    assert!(matches!(
        verify_stored_identity(&original),
        Err(WriterError::Invalid(_))
    ));
}
