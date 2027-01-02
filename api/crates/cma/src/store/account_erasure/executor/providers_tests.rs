use super::super::tests::migrated_debt;
use super::debt::corrupt_debt;
use super::*;
use crate::store::outbox_debts::CredentialTarget;

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_issuance_requires_the_exact_sandbox_aggregate() {
    use crate::store::account_erasure::tests::{database, sandbox};

    let db = database().await;
    let id = "sbx_fixture";
    let owner = "fixture-owner";
    sandbox(&db, owner, id).await;
    let sandboxes = db.collection::<Document>("sandboxes");
    let filter = doc! {"_id": id};
    let row = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
    assert!(!row.contains_key("credential_issuance_fence"));
    let current = crate::store::sandboxes::read_sandbox(&row).unwrap();
    let retained = retained_issuances(&db, &current).await.unwrap();
    assert!(!retained.missing_proof && retained.operations.is_empty());

    let mut stale = current.clone();
    stale.revision += 1;
    assert!(matches!(retained_issuances(&db, &stale).await, Err(error) if error == unavailable()));
    for (field, scalar) in [
        ("owner", Bson::String(owner.into())),
        (
            "revision",
            Bson::Int64(i64::try_from(current.revision).unwrap()),
        ),
    ] {
        let mut changed = Document::new();
        changed.insert(field, vec![scalar.clone()]);
        sandboxes
            .update_one(filter.clone(), doc! {"$set": changed})
            .await
            .unwrap();
        assert!(
            matches!(retained_issuances(&db, &current).await, Err(error) if error == unavailable()),
            "{field} must still be scalar at the majority read",
        );
        let mut restored = Document::new();
        restored.insert(field, scalar);
        sandboxes
            .update_one(filter.clone(), doc! {"$set": restored})
            .await
            .unwrap();
        assert!(retained_issuances(&db, &current).await.is_ok());
    }
    assert_eq!(sandboxes.delete_one(filter).await.unwrap().deleted_count, 1);
    assert!(
        matches!(retained_issuances(&db, &current).await, Err(error) if error == unavailable())
    );
    db.drop().await.unwrap();
}

#[test]
fn credential_debt_requires_every_native_writer_target_to_decode() {
    let targets = vec![
        CredentialTarget::Key {
            provider_identity: "fixture-issuer".into(),
            provider_key_id: "fixture-key".into(),
        },
        CredentialTarget::Mint {
            mint_op_id: "mint_fixture".into(),
            provider_identity: "fixture-issuer".into(),
            request_digest: "a".repeat(64),
        },
    ];
    let mut debt = doc! {
        "_id": "fixture-debt", "debt_key": "fixture-debt", "kind": "credential_revoke",
        "resource_kind": "sandbox", "resource_id": "sbx_fixture", "sandbox_id": "sbx_fixture",
        "owner_id": "fixture-owner", "op_id": "fixture-retire", "op_fence": 1_i64,
        "payload": {"targets": mongodb::bson::serialize_to_bson(&targets).unwrap()},
    };
    debt.insert(
        "captured",
        doc! {"key": [{"provider_key_id": "captured-first"}, {"provider_key_id": "captured-last"}]},
    );
    let mut retained = Retained::default();
    collect_debt_targets(&debt, &mut retained).unwrap();
    assert_eq!(
        retained.keys,
        BTreeSet::from([
            "fixture-key".into(),
            "captured-first".into(),
            "captured-last".into()
        ]),
    );
    assert_eq!(
        retained.operations,
        BTreeSet::from(["mint_fixture".to_owned()])
    );

    let mut missing = debt.clone();
    missing
        .get_document_mut("payload")
        .unwrap()
        .remove("targets");
    assert_eq!(
        collect_debt_targets(&missing, &mut Retained::default()),
        Err(corrupt_debt())
    );

    debt.get_document_mut("payload")
        .unwrap()
        .get_array_mut("targets")
        .unwrap()
        .push(Bson::Int64(7));
    assert_eq!(
        collect_debt_targets(&debt, &mut Retained::default()),
        Err(corrupt_debt())
    );
}

#[test]
fn native_credential_debt_requires_a_sole_mint_guard_and_valid_nested_keys() {
    let guard = doc! {
        "kind": "credential_revoke",
        "resource_id": "sandbox",
        "payload": {"mint_op_id": " mint-preserved "},
        "captured": [{"provider_key_id": "captured-first"}, {"provider_key_id": "captured-last"}],
    };
    let mut retained = Retained::default();
    collect_debt_targets(&guard, &mut retained).unwrap();
    assert_eq!(
        retained.operations,
        BTreeSet::from([" mint-preserved ".into()])
    );
    assert_eq!(
        retained.keys,
        BTreeSet::from(["captured-first".into(), "captured-last".into()]),
    );

    let mut extra = guard.clone();
    extra
        .get_document_mut("payload")
        .unwrap()
        .insert("another", true);
    assert_eq!(
        collect_debt_targets(&extra, &mut Retained::default()),
        Err(corrupt_debt()),
    );

    for bad in [
        Bson::Null,
        Bson::String("\u{2003}".into()),
        Bson::String("key\u{0085}control".into()),
    ] {
        let mut malformed = guard.clone();
        malformed.insert(
            "captured",
            doc! {"keys": [{"provider_key_id": "first"}, {"provider_key_id": bad}]},
        );
        assert_eq!(
            collect_debt_targets(&malformed, &mut Retained::default()),
            Err(corrupt_debt()),
        );
    }
}

#[test]
fn credential_debt_retains_the_historical_mint_and_captured_key() {
    let mut debt = migrated_debt(
        "credential_revoke",
        doc! {
            "mint_op_id": "mint_historical",
            "provider_identity": "fixture-issuer",
            "request_digest": "a".repeat(64),
        },
        "sbx_fixture",
        "fixture-owner",
    );
    debt.insert(
        "credential_issuance_authority",
        doc! {"targets": [{"target": {"provider_key_id": "historical-key"}}]},
    );
    let mut retained = Retained::default();
    collect_debt_targets(&debt, &mut retained).unwrap();
    assert_eq!(retained.keys, BTreeSet::from(["historical-key".to_owned()]));
    assert_eq!(
        retained.operations,
        BTreeSet::from(["mint_historical".to_owned()])
    );
    let mut malformed = debt;
    malformed
        .get_document_mut("payload")
        .unwrap()
        .insert("mint_op_id", Bson::Null);
    assert_eq!(
        collect_debt_targets(&malformed, &mut Retained::default()),
        Err(corrupt_debt())
    );
}

#[test]
fn credential_debt_retains_every_migrated_key_and_refuses_bad_entries() {
    let mut debt = migrated_debt(
        "credential_revoke",
        doc! {"legacy_provider_key_ids": ["legacy-key-a", "legacy-key-b"]},
        "sbx_fixture",
        "fixture-owner",
    );
    let mut retained = Retained::default();
    collect_debt_targets(&debt, &mut retained).unwrap();
    assert!(retained.operations.is_empty());
    assert_eq!(
        retained.keys,
        BTreeSet::from(["legacy-key-a".to_owned(), "legacy-key-b".to_owned()])
    );

    debt.get_document_mut("payload")
        .unwrap()
        .get_array_mut("legacy_provider_key_ids")
        .unwrap()
        .push(Bson::Int64(7));
    assert_eq!(
        collect_debt_targets(&debt, &mut Retained::default()),
        Err(corrupt_debt())
    );
}

#[test]
fn migrated_credential_debt_keeps_unobserved_issuance_and_rejects_empty_evidence() {
    let debt =
        |payload| migrated_debt("credential_revoke", payload, "sbx_fixture", "fixture-owner");
    let mut retained = Retained::default();
    collect_debt_targets(&debt(doc! {"legacy_unobserved": true}), &mut retained).unwrap();
    assert!(retained.missing_proof);
    assert!(retained.keys.is_empty());
    assert!(retained.operations.is_empty());

    for payload in [
        doc! {"legacy_unobserved": "true", "legacy_provider_key_ids": ["known-key"]},
        doc! {},
        doc! {"legacy_unobserved": false, "legacy_provider_key_ids": Bson::Array(Vec::new())},
    ] {
        assert_eq!(
            collect_debt_targets(&debt(payload), &mut Retained::default()),
            Err(corrupt_debt())
        );
    }
}

#[test]
fn migrated_debt_kind_must_match_its_derived_key() {
    let mut debt = migrated_debt(
        "credential_revoke",
        doc! {"legacy_provider_key_ids": ["legacy-key"]},
        "sbx_fixture",
        "fixture-owner",
    );
    debt.insert("kind", "home_storage_release");
    assert_eq!(
        collect_debt_targets(&debt, &mut Retained::default()),
        Err(corrupt_debt())
    );

    let home = migrated_debt(
        "home_storage_release",
        doc! {"legacy_runtime": {"allocation_id": "fixture-allocation"}},
        "sbx_fixture",
        "fixture-owner",
    );
    let mut retained = Retained::default();
    collect_debt_targets(&home, &mut retained).unwrap();
    assert!(!retained.missing_proof && retained.keys.is_empty() && retained.operations.is_empty());
}

#[test]
fn issuance_custody_distinguishes_absent_damaged_and_foreign_evidence() {
    assert_eq!(issuance_fence_marker(None), Ok(false));
    assert_eq!(issuance_fence_marker(Some(&Bson::Int64(0))), Ok(false));
    assert_eq!(issuance_fence_marker(Some(&Bson::Int64(1))), Ok(true));
    for invalid in [
        Bson::Int64(-1),
        Bson::Int32(1),
        Bson::Null,
        Bson::Array(vec![Bson::Int64(1)]),
    ] {
        assert_eq!(
            issuance_fence_marker(Some(&invalid)),
            Err(record_failure(Error::InvalidRecord("sandboxes"))),
        );
    }

    for (found_sandbox, found_owner, accepted) in [
        ("sbx_owned", "owner", true),
        ("sbx_other", "owner", false),
        ("sbx_owned", "other", false),
    ] {
        let observed = MintObservation::Read(CanonicalMint {
            sandbox: found_sandbox,
            owner: found_owner,
            operation: "mint_fixture",
        });
        let expected = if accepted {
            MintRetention::Operation("mint_fixture")
        } else {
            MintRetention::MissingProof
        };
        assert_eq!(
            retained_mint("sbx_owned", "owner", true, observed),
            expected
        );
    }
    assert_eq!(
        retained_mint("sbx_owned", "owner", true, MintObservation::Absent),
        MintRetention::MissingProof,
    );
    assert_eq!(
        retained_mint("sbx_owned", "owner", false, MintObservation::Absent),
        MintRetention::None,
    );
    assert_eq!(
        retained_mint("sbx_owned", "owner", false, MintObservation::Unreadable),
        MintRetention::MissingProof,
    );
}

#[test]
fn issued_inventory_matches_the_full_list_by_original_key_or_mint() {
    let retained = Retained {
        keys: BTreeSet::from(["known-key".into()]),
        operations: BTreeSet::from(["mint-kept".into()]),
        missing_proof: false,
    };
    let issued = [
        ("unrelated", "foreign-mint"),
        ("from-mint", "mint-kept"),
        ("known-key", "different-mint"),
        ("last-mint", "mint-kept"),
    ]
    .map(|(id, operation)| IssuedKey {
        id: id.into(),
        operation: operation.into(),
    });
    assert_eq!(
        issued_key_matches(&issued, &retained),
        ["from-mint", "known-key", "last-mint"],
    );
    assert!(issued_key_matches(&issued[..1], &retained).is_empty());
}

#[test]
fn revocation_only_acknowledges_missing_or_conflict() {
    for status in 100..=599 {
        assert_eq!(
            issuer_revoke_acknowledged(Some(status)),
            matches!(status, 404 | 409)
        );
    }
    assert!(!issuer_revoke_acknowledged(None));
}

#[test]
fn only_the_final_owner_read_completes_credential_erasure() {
    assert_eq!(credential_step(true, false), CredentialStep::RetainSandbox);
    assert_eq!(credential_step(false, false), CredentialStep::RevokeAndWait);
    assert_eq!(credential_step(false, true), CredentialStep::RevokeAndWait);
    assert_eq!(credential_step(true, true), CredentialStep::Complete);
}
