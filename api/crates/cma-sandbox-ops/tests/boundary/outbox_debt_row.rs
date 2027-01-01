//! Real stored debt rows through the checks that every worker runs first.

use bson::{doc, Bson, Document};
use cma_core_store::outbox_debt_storage::WriterError;
use cma_sandbox_ops::outbox_records::candidate::candidate;
use cma_sandbox_ops::outbox_records::credential_seal::{
    decode_sealed_credential_authority, validate_sealed_credential_authority,
};
use cma_sandbox_ops::outbox_records::identity::DebtOriginExt as _;
use cma_sandbox_ops::outbox_records::stored_identity::{verify_stored_identity, RowChecks};
use cma_sandbox_ops::outbox_records::DebtPayload;
use cma_sandbox_ops::outbox_shared_values::{CredentialTarget, DebtResource, Origin};
use cma_types::{sandbox_shard_id, CompensationDebtKind, SandboxId, SubjectId};
use CompensationDebtKind::{ChannelUnbind, CredentialRevoke};

const CHECKS: RowChecks = RowChecks {
    supplemental_key: |row| match row.get("retirement_credential_supplement") {
        None => Ok(None),
        Some(Bson::String(key)) => Ok(Some(key.clone())),
        Some(_) => Err(WriterError::Invalid("supplement")),
    },
    mint_name: |name| name.starts_with("mint_"),
};

fn origin() -> Origin {
    Origin {
        resource: DebtResource::Sandbox(SandboxId("sandbox".into())),
        op_id: "operation".into(),
        sandbox_id: SandboxId("sandbox".into()),
        owner_id: SubjectId::new("owner"),
        op_fence: 2,
        write_fence: 2,
    }
}

fn target(key_id: &str) -> CredentialTarget {
    CredentialTarget::Key {
        provider_identity: "a".repeat(64),
        provider_key_id: key_id.into(),
    }
}

/// A pending debt of one provider key, with the authority it was issued under.
fn row() -> Document {
    let target = bson::serialize_to_document(&target("key")).unwrap();
    let mut row = doc! {
        "kind": CredentialRevoke.as_str(),
        "resource_kind": "sandbox", "resource_id": "sandbox",
        "sandbox_id": "sandbox", "owner_id": "owner", "op_id": "operation", "op_fence": 2_i64,
        "shard_id": i32::from(sandbox_shard_id("sandbox")), "source_guard": Bson::Null,
        "payload": {"targets": [&target]},
        "credential_issuance_authority": {
            "owner_id": "owner", "sandbox_id": "sandbox",
            "targets": [{
                "target": &target,
                "issuance": {
                    "mint_op_id": "mint_one", "request_digest": "d".repeat(64), "generation": 2_i64,
                },
            }],
        },
        "status": "pending", "created_at_ms": 1_i64, "next_attempt_at_ms": 7_i64,
        "attempts": 3_i64, "claim_revision": 5_i64,
    };
    rekey(&mut row, &origin().debt_key(CredentialRevoke));
    row
}

fn rekey(row: &mut Document, key: &str) {
    row.insert("_id", key);
    row.insert("debt_key", key);
}

/// The row with one field replaced, or taken away.
fn with(field: &str, value: Option<Bson>) -> Document {
    let mut row = row();
    match value {
        Some(value) => drop(row.insert(field, value)),
        None => drop(row.remove(field)),
    }
    row
}

fn detail<T: std::fmt::Debug>(result: Result<T, WriterError>) -> &'static str {
    match result {
        Err(WriterError::Invalid(detail)) => detail,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_stored_row_keeps_its_own_key() {
    verify_stored_identity(&row(), CHECKS).unwrap();
    let envelope = "stored debt envelope";
    let other = Some(Bson::from("other"));
    let shard = i32::from(sandbox_shard_id("sandbox"));
    for wrong in [
        with("_id", other.clone()),
        with("debt_key", other.clone()),
        with("op_fence", Some(Bson::Int64(3))),
        with("kind", Some(ChannelUnbind.as_str().into())),
        with("shard_id", Some(Bson::Int32((shard + 1) % 1024))),
        with("attempts", Some(Bson::Int64(-1))),
    ] {
        assert_eq!(detail(verify_stored_identity(&wrong, CHECKS)), envelope);
    }
    for absent in ["created_at_ms", "next_attempt_at_ms", "status"] {
        assert!(verify_stored_identity(&with(absent, None), CHECKS).is_err());
    }
    // The debt key uses the resource, kind and fence. The operation is carried separately.
    let renamed = with("op_id", Some("different-operation".into()));
    verify_stored_identity(&renamed, CHECKS).unwrap();
    assert_eq!(
        candidate(&renamed, CHECKS).unwrap().origin.unwrap().op_id,
        "different-operation"
    );
    assert!(verify_stored_identity(&with("op_id", Some(" ".into())), CHECKS).is_err());
    assert!(verify_stored_identity(&with("resource_id", other), CHECKS).is_err());

    // A later retirement debt stands under the application's key, and only under that one.
    let mut later = with("retirement_credential_supplement", Some("later".into()));
    assert_eq!(detail(verify_stored_identity(&later, CHECKS)), envelope);
    rekey(&mut later, "later");
    verify_stored_identity(&later, CHECKS).unwrap();
    later.remove("retirement_credential_supplement");
    assert_eq!(detail(verify_stored_identity(&later, CHECKS)), envelope);
    let damaged = with("retirement_credential_supplement", Some(Bson::Null));
    assert_eq!(
        detail(verify_stored_identity(&damaged, CHECKS)),
        "supplement"
    );

    // A row from before the recorded operation keeps the key of the migration.
    let mut historical = row();
    for field in ["resource_kind", "resource_id", "op_id"] {
        historical.remove(field);
    }
    // A Sandbox debt has the same key in both formats.
    verify_stored_identity(&historical, CHECKS).unwrap();
    let key = cma_service_migrations::atomic_lifecycle::debt_key;
    assert_eq!(
        historical.get_str("_id").unwrap(),
        key("sandbox", CredentialRevoke.as_str(), 2)
    );
    let mut partial = historical.clone();
    partial.insert("op_id", "operation");
    assert!(verify_stored_identity(&partial, CHECKS).is_err());
    rekey(
        &mut historical,
        &key("sandbox", CredentialRevoke.as_str(), 3),
    );
    assert_eq!(
        detail(verify_stored_identity(&historical, CHECKS)),
        envelope
    );
}

/// The row with one value of its stored authority replaced.
fn sealed(path: &[&str], value: impl Into<Bson>) -> Document {
    let mut row = row();
    let mut seal = row
        .get_document_mut("credential_issuance_authority")
        .unwrap();
    let (field, parents) = path.split_last().unwrap();
    for parent in parents {
        seal = match *parent {
            "0" => seal.get_array_mut("targets").unwrap()[0]
                .as_document_mut()
                .unwrap(),
            name => seal.get_document_mut(name).unwrap(),
        };
    }
    seal.insert(*field, value);
    row
}

#[test]
fn a_sealed_authority_belongs_to_its_own_row() {
    let read = |row: &Document| decode_sealed_credential_authority(row, CHECKS);
    let authority = read(&row()).unwrap().unwrap();
    assert_eq!(authority.targets[0].target, target("key"));
    assert_eq!(
        read(&with("credential_issuance_authority", None)).unwrap(),
        None
    );

    let text = "sealed credential issuance authority";
    let other = bson::serialize_to_document(&target("other")).unwrap();
    let twice = [Bson::from(other.clone()), other.clone().into()];
    for wrong in [
        sealed(&["owner_id"], "other"),
        sealed(&["sandbox_id"], "other"),
        sealed(&["unknown"], "field"),
        sealed(&["0", "target"], other.clone()),
        sealed(&["0", "issuance", "mint_op_id"], "one"),
        sealed(&["0", "issuance", "request_digest"], "D".repeat(64)),
        sealed(&["0", "issuance", "generation"], 0_i64),
        with("_id", Some("other".into())),
        with("owner_id", Some("other".into())),
        with("kind", Some(ChannelUnbind.as_str().into())),
        with("payload", Some(doc! {"targets": [other]}.into())),
        with("payload", Some(doc! {"targets": twice.to_vec()}.into())),
        with("payload", None),
    ] {
        assert_eq!(detail(read(&wrong)), text, "{wrong}");
    }

    // The same check without a stored row, for an authority that is about to be written.
    let check = |owner: &str, sandbox: &str, targets: &[CredentialTarget]| {
        let (owner, sandbox) = (SubjectId::new(owner), SandboxId(sandbox.into()));
        validate_sealed_credential_authority(
            &authority,
            &owner,
            &sandbox,
            targets,
            CHECKS.mint_name,
        )
    };
    check("owner", "sandbox", &[target("key")]).unwrap();
    assert_eq!(detail(check("other", "sandbox", &[target("key")])), text);
    assert_eq!(detail(check("owner", "other", &[target("key")])), text);
    assert_eq!(detail(check("owner", "sandbox", &[target("other")])), text);
    assert_eq!(detail(check("owner", "sandbox", &[])), text);
}

#[test]
fn a_found_debt_keeps_every_stored_value() {
    let claim = doc! {"member": "member", "expires_at_ms": 9_i64};
    let mut stored = row();
    stored.insert("claim", claim.clone());
    stored.insert("unknown", "kept out");
    let found = candidate(&stored, CHECKS).unwrap();
    assert_eq!(found.debt_key, origin().debt_key(CredentialRevoke));
    assert_eq!(
        (found.sandbox_id.as_str(), found.kind),
        ("sandbox", CredentialRevoke)
    );
    assert_eq!(found.owner_id, SubjectId::new("owner"));
    assert_eq!(found.origin, Some(origin()));
    assert_eq!(found.payload, DebtPayload::Credentials(vec![target("key")]));
    assert_eq!(found.shard_id, sandbox_shard_id("sandbox"));
    assert_eq!((found.attempts, found.next_attempt_at_ms), (3, 7));
    assert_eq!(found.claim_revision, Some(5));
    assert_eq!(found.origin_fence, Some(2));
    assert_eq!(found.stored_origin_fence, Some(Bson::Int64(2)));
    assert_eq!(found.stored_claim, Some(claim.into()));
    assert_eq!(found.stored_claim_revision, Some(Bson::Int64(5)));
    assert!(found.credential_issuance_authority.is_some());
    // The effect is exactly the named fields, as they are stored.
    for (field, value) in &found.stored_effect {
        assert_eq!(stored.get(field), Some(value), "{field}");
    }
    assert!(found.stored_effect.contains_key("source_guard"));
    for field in ["unknown", "claim", "status", "next_attempt_at_ms"] {
        assert!(!found.stored_effect.contains_key(field), "{field}");
    }

    // A damaged key, payload or authority is found, but nothing may act on it.
    for wrong in [
        with("claim", Some(doc! {"member": "member", "lease_until_ms": 9_i64}.into())),
        with("debt_key", Some("other".into())),
        with("payload", None),
        sealed(&["owner_id"], "other"),
    ] {
        let found = candidate(&wrong, CHECKS).unwrap();
        assert!(matches!(found.payload, DebtPayload::Invalid(_)), "{wrong}");
        assert_eq!(found.effect_key("revoke", "key"), None);
    }
    for absent in [
        "_id",
        "sandbox_id",
        "owner_id",
        "kind",
        "shard_id",
        "attempts",
    ] {
        assert!(candidate(&with(absent, None), CHECKS).is_err(), "{absent}");
    }
}
