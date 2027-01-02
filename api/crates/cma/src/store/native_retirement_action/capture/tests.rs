use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::outbox_debts::DebtResource;
use layer2_core::{SandboxId, SubjectId};

mod child_settlement;
mod credential_custody;
mod fixtures;
mod migrated_mint;
mod pool_claim_cleanup;
mod startup;

fn origin() -> Origin {
    let sandbox_id = SandboxId("retirement-fixture".into());
    Origin {
        resource: DebtResource::Sandbox(sandbox_id.clone()),
        sandbox_id,
        owner_id: SubjectId("owner-fixture".into()),
        op_id: "retire-fixture".into(),
        op_fence: 5,
        write_fence: 7,
    }
}

fn plan(origin: &Origin) -> DebtPlan<'_> {
    DebtPlan {
        origin,
        intents: Vec::new(),
        no_effect: Vec::new(),
    }
}

fn empty_inventory(plan: &mut DebtPlan<'_>) -> ExpectedDebtGroups {
    ExpectedDebtGroups {
        credential: plan.group(CompensationDebtKind::CredentialRevoke, None, Vec::new()),
        channel: plan.group(CompensationDebtKind::ChannelUnbind, None, Vec::new()),
        home: plan.group(CompensationDebtKind::HomeStorageRelease, None, Vec::new()),
    }
}

#[test]
fn retirement_empty_inventory_preserves_original_custody_across_takeover() {
    let accepted = origin();
    let mut owner = plan(&accepted);
    let debts = empty_inventory(&mut owner);
    assert!(validate_expected_debts(&accepted, &debts).is_ok());
    let successor = Origin {
        write_fence: accepted.write_fence + 1,
        ..accepted.clone()
    };
    let mut resumed = plan(&successor);
    assert_eq!(empty_inventory(&mut resumed), debts);
    assert_eq!(owner.no_effect, resumed.no_effect);
    assert_eq!(owner.no_effect.len(), 3);
    assert!(owner.intents.is_empty());
    assert!(owner.no_effect.iter().all(|proof| {
        proof.owner_id == accepted.owner_id
            && proof.sandbox_id == accepted.sandbox_id
            && proof.op_id == accepted.op_id
            && proof.origin_fence == accepted.op_fence
    }));
}

#[test]
fn retirement_inventory_rejects_superseded_operation_and_wrong_groups() {
    let accepted = origin();
    let mut original = plan(&accepted);
    let expected = empty_inventory(&mut original);
    for changed in [
        Origin {
            op_id: "successor".into(),
            ..accepted.clone()
        },
        Origin {
            op_fence: accepted.op_fence + 1,
            ..accepted.clone()
        },
        {
            let sandbox_id = SandboxId("foreign".into());
            Origin {
                resource: DebtResource::Sandbox(sandbox_id.clone()),
                sandbox_id,
                ..accepted.clone()
            }
        },
    ] {
        assert!(validate_expected_debts(&changed, &expected).is_err());
    }

    let mut swapped = expected.clone();
    std::mem::swap(&mut swapped.credential, &mut swapped.home);
    assert!(validate_expected_debts(&accepted, &swapped).is_err());
}

#[test]
fn retirement_inventory_neither_duplicates_old_debt_nor_creates_a_no_effect_proof() {
    let accepted = origin();
    let debt_kind = CompensationDebtKind::HomeStorageRelease;
    let inherited = DebtRef {
        key: "b".repeat(64),
        kind: debt_kind,
        origin_fence: 3,
    };
    let mut original = plan(&accepted);
    let mut debts = empty_inventory(&mut original);
    let mut inherited_plan = plan(&accepted);
    debts.home = inherited_plan.group(debt_kind, None, vec![inherited.clone(), inherited.clone()]);
    assert_eq!(
        debts.home,
        ExpectedDebtGroup::Debts {
            debts: vec![inherited.clone()]
        }
    );
    assert!(validate_expected_debts(&accepted, &debts).is_ok());
    assert!(inherited_plan.no_effect.is_empty());
    assert!(inherited_plan.intents.is_empty());

    debts.home = ExpectedDebtGroup::Debts {
        debts: vec![inherited.clone(), inherited],
    };
    assert!(validate_expected_debts(&accepted, &debts).is_err());
    debts.home = ExpectedDebtGroup::Debts { debts: Vec::new() };
    assert!(validate_expected_debts(&accepted, &debts).is_err());
}

#[test]
fn independent_debt_references_can_cross_the_parent_fence() {
    let accepted = origin();
    let mut original = plan(&accepted);
    let mut debts = empty_inventory(&mut original);
    let kind = CompensationDebtKind::ChannelUnbind;
    let mut independent = plan(&accepted);
    debts.channel = independent.group(
        kind,
        None,
        ['a', 'b', 'c']
            .into_iter()
            .zip([4, 5, 6])
            .map(|(key, origin_fence)| DebtRef {
                key: key.to_string().repeat(64),
                kind,
                origin_fence,
            })
            .collect(),
    );
    assert!(validate_expected_debts(&accepted, &debts).is_ok());
    assert!(independent.no_effect.is_empty());
    debts.channel = ExpectedDebtGroup::Debts {
        debts: vec![DebtRef {
            key: accepted.debt_key(kind),
            kind,
            origin_fence: accepted.op_fence + 1,
        }],
    };
    assert!(validate_expected_debts(&accepted, &debts).is_err());
}

#[test]
fn retirement_expected_debts_check_every_home_reference() {
    let origin = origin();
    let mut plan = plan(&origin);
    let mut expected = empty_inventory(&mut plan);
    let kind = CompensationDebtKind::HomeStorageRelease;
    let earlier = DebtRef {
        key: "a".repeat(64),
        kind,
        origin_fence: origin.op_fence - 1,
    };
    let admitted = DebtRef {
        key: origin.debt_key(kind),
        kind,
        origin_fence: origin.op_fence,
    };

    expected.home = ExpectedDebtGroup::Debts {
        debts: vec![earlier.clone(), admitted.clone()],
    };
    assert!(validate_expected_debts(&origin, &expected).is_ok());

    for invalid in [
        earlier.clone(),
        DebtRef {
            kind: CompensationDebtKind::ChannelUnbind,
            ..admitted.clone()
        },
        DebtRef {
            origin_fence: origin.op_fence + 1,
            ..admitted
        },
    ] {
        for debts in [
            vec![earlier.clone(), invalid.clone()],
            vec![invalid, earlier.clone()],
        ] {
            expected.home = ExpectedDebtGroup::Debts { debts };
            assert!(validate_expected_debts(&origin, &expected).is_err());
        }
    }
}

#[test]
fn only_the_outbox_identity_duplicate_can_replay_a_retirement_body() {
    use super::super::OutboxIdentityCollision;
    use crate::store::outbox_debts::WriterError;
    use mongodb::error::{
        BulkWriteError, CommandError, ErrorKind, InsertManyError, WriteError, WriteFailure,
    };
    for (collection, index, retry) in [
        ("outbox_debts", "_id_", true),
        ("outbox_debts", "debt_key_1", true),
        ("outbox_debts", "unrelated_unique", false),
        ("sandbox_events", "_id_", false),
    ] {
        let wire = doc! {
            "index": 0_i64,
            "code": 11000,
            "errmsg": format!("E11000 duplicate key error collection: fixture.{collection} index: {index} dup key: {{ _id: fixture }}"),
        };
        let write: WriteError = bson::deserialize_from_document(wire.clone()).unwrap();
        let command: CommandError = bson::deserialize_from_document(wire.clone()).unwrap();
        let insert_many: InsertManyError = bson::deserialize_from_document(doc! {
            "writeErrors": [wire],
        })
        .unwrap();
        let mut bulk = BulkWriteError::default();
        bulk.write_errors.insert(0, write.clone());
        for kind in [
            ErrorKind::Write(WriteFailure::WriteError(write)),
            ErrorKind::Command(command),
            ErrorKind::InsertMany(insert_many),
            ErrorKind::BulkWrite(bulk),
        ] {
            let error: mongodb::error::Error = kind.into();
            let original = error.to_string();
            let RetirementApplyError::Driver(error) = debt_writer_error(WriterError::Mongo(error))
            else {
                panic!("expected the duplicate driver error");
            };
            assert_eq!(super::super::retryable_body_error(&error), retry);
            let source = error.get_custom::<OutboxIdentityCollision>();
            assert_eq!(source.is_some(), retry);
            assert_eq!(
                source.map_or(&error, |collision| &collision.0).to_string(),
                original
            );
        }
    }
}

#[test]
fn historical_key_coverage_preserves_issuer_ambiguity() {
    use crate::store::native_retirement_action::transaction::HistoricalObligations;
    let mut historical = HistoricalObligations::default();
    let kind = CompensationDebtKind::CredentialRevoke;
    let sandbox_id = "sbx_historical_key";
    let key = cma_service_migrations::atomic_lifecycle::debt_key(sandbox_id, kind.as_str(), 1);
    let row = doc! {
        "_id": &key, "debt_key": &key, "sandbox_id": sandbox_id, "owner_id": "owner-fixture",
        "kind": kind.as_str(), "op_fence": 1_i64, "status": "pending", "attempts": 0_i32,
        "created_at_ms": 1_000_i64, "next_attempt_at_ms": 1_000_i64,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox_id)),
        "payload": { "legacy_provider_key_ids": ["historical-key"] },
    };
    historical.record(&row, kind, true).unwrap();
    let key = |issuer: &str| CredentialTarget::Key {
        provider_identity: issuer.into(),
        provider_key_id: "historical-key".into(),
    };
    assert!(historical.covers_credential_key("historical-key", Some(1), 1));
    assert!(!historical.covers_credential_key("historical-key", Some(2), 2));
    historical.credential.push(key("first-issuer"));
    assert!(historical.covers_credential_key("historical-key", None, 0));
    assert!(!historical.covers_credential_key("historical-key", Some(2), 1));
    historical.credential.push(key("second-issuer"));
    assert!(!historical.covers_credential_key("historical-key", None, 0));
    assert!(!historical.covers_credential_key("unrelated-key", None, 0));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn seal_preserves_migrated_debt_when_the_native_counter_starts_at_its_fence() {
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use layer2_core::sandbox::store::SandboxStore as _;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "b5_legacy_collision_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let mut parent =
        crate::store::sandbox_mongo_integration_tests::sandbox("sbx_migrated_collision");
    let original_scope = credential_custody::configure_original_connection(&mut parent);
    store.create_sandbox(parent.clone()).await.unwrap();
    let parents = database.collection::<Document>("sandboxes");
    let filter = doc! { "_id": parent.id.as_str() };
    parents
        .update_one(filter.clone(), doc! { "$unset": { "op_lease": "" } })
        .await
        .unwrap();
    let kind = CompensationDebtKind::CredentialRevoke;
    let key =
        cma_service_migrations::atomic_lifecycle::debt_key(parent.id.as_str(), kind.as_str(), 1);
    let migrated = doc! {
        "_id": &key, "debt_key": &key, "sandbox_id": parent.id.as_str(),
        "owner_id": parent.owner.as_str(), "kind": kind.as_str(), "op_fence": 1_i64,
        "payload": { "legacy_provider_key_ids": ["migrated-key"] },
        "status": "pending", "attempts": 0_i32,
        "next_attempt_at_ms": 1_000_i64, "created_at_ms": 1_000_i64,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str())),
    };
    let debts = database.collection::<Document>("outbox_debts");
    debts.insert_one(migrated.clone()).await.unwrap();
    let original_grant = layer2_core::sandbox::RetirementAuthorityVersion {
        grant: [37; 16],
        scope: original_scope,
        granted_at_ms: 1_700_000_000_000,
        token_generation: Some(6),
    };
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": parent.id.as_str(), "document_schema_version": 1_i64, "record": {
                "operation_id": "mint_00000000-0000-4000-8000-000000000011", "sandbox_id": parent.id.as_str(),
                "owner": parent.owner.as_str(), "generation": 1_i64,
                "identity": { "kind": "prepared", "provider_identity": "a".repeat(64),
                              "request_digest": "b".repeat(64) },
                "original_holder": "fixture-manager", "original_fence": 1_i64,
                "created_at": &parent.created_at, "next_check_at": &parent.created_at,
                "state": "accepted",
                "owner_authority": bson::serialize_to_document(&original_grant).unwrap(),
            },
        })
        .await
        .unwrap();
    credential_custody::seed(&database, &parent).await;
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "retire-collision-fixture",
        member: "fixture-manager",
        now_ms: 1_800_000_000_000,
    };
    credential_custody::reject_malformed_issuance(&database, &store, &parent, &request).await;
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("expected both original and fresh credential debt at admission");
    };
    assert_eq!(receipt.op_fence, 2);
    assert_eq!(
        debts.find_one(doc! { "_id": &key }).await.unwrap(),
        Some(migrated)
    );
    let new_key = layer2_core::DeterministicKeyTree::new(parent.id.as_str(), request.op_id, 2)
        .compensation_debt_key(kind);
    let row = debts
        .find_one(doc! { "_id": &new_key, "op_id": request.op_id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "pending");
    let authority = crate::store::outbox_debts::decode_sealed_credential_authority(&row)
        .unwrap()
        .unwrap();
    assert_eq!(authority.owner_id, parent.owner);
    assert_eq!(authority.sandbox_id, parent.id);
    let mint = authority
        .targets
        .iter()
        .find(|entry| matches!(entry.target, CredentialTarget::Mint { .. }))
        .unwrap();
    assert_eq!(mint.original_grant, Some(original_grant));
    assert_eq!(
        mint.connection_ref.as_deref(),
        Some(credential_custody::CONNECTION)
    );
    assert_eq!(mint.issuance.as_ref().unwrap().generation, 1);
    assert_eq!(
        mint.issuance.as_ref().unwrap().mint_op_id,
        "mint_00000000-0000-4000-8000-000000000011"
    );
    credential_custody::prove_finalization(&database, &store, &parent, &new_key, &authority).await;
    let parent_row = parents.find_one(filter).await.unwrap().unwrap();
    assert!(!parent_row.contains_key("retirement_preemption"));
    let groups: ExpectedDebtGroups = bson::deserialize_from_document(
        parent_row
            .get_document("retirement_expected_debt_groups")
            .unwrap()
            .clone(),
    )
    .unwrap();
    let ExpectedDebtGroup::Debts { debts: expected } = groups.credential else {
        panic!("expected both payable credential references");
    };
    let exact = [(key, 1), (new_key, 2)].map(|(key, origin_fence)| DebtRef {
        key,
        kind,
        origin_fence,
    });
    assert_eq!(expected.len(), exact.len());
    assert!(exact.iter().all(|debt| expected.contains(debt)));
    assert_eq!(
        store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    database.drop().await.unwrap();
}

#[test]
fn retirement_inventory_round_trips_exact_expected_groups_and_refuses_extra_fields() {
    let accepted = origin();
    let mut original = plan(&accepted);
    let debts = empty_inventory(&mut original);
    let mut document = bson::serialize_to_document(&debts).unwrap();
    let read: ExpectedDebtGroups = bson::deserialize_from_document(document.clone()).unwrap();
    assert_eq!(read, debts);
    assert!(validate_expected_debts(&accepted, &read).is_ok());
    document.insert("other_obligation", Bson::Null);
    assert!(bson::deserialize_from_document::<ExpectedDebtGroups>(document).is_err());
}

#[test]
fn migrated_slot_release_remains_anchored_to_the_original_counter() {
    use crate::sandbox::native_retire::RetirementReceipt;
    use crate::store::native_retirement_action::transaction::slot_release_origin;
    let accepted = origin();
    let receipt = RetirementReceipt {
        sandbox_id: accepted.sandbox_id,
        owner: accepted.owner_id,
        op_id: accepted.op_id,
        op_fence: accepted.op_fence,
        accepted_at_ms: 1_000,
    };
    for counter in [Bson::Int32(19), Bson::Int64(19)] {
        let mut migrated = doc! {
            "status": "failed",
            "record": { "work": { "next_fence": counter } },
            "owner_slot_released": true,
        };
        let expected = doc! { "op_id": Bson::Null, "op_fence": 18_i64 };
        assert_eq!(slot_release_origin(&migrated, &receipt).unwrap(), expected);
        migrated.insert(
            "quota_release_acknowledgement",
            doc! {
                "op_id": Bson::Null, "origin_fence": 18_i64,
            },
        );
        assert_eq!(slot_release_origin(&migrated, &receipt).unwrap(), expected);
        migrated.insert("owner_slot_release_origin", expected.clone());
        migrated.insert("status", "retiring");
        assert_eq!(slot_release_origin(&migrated, &receipt).unwrap(), expected);
        migrated.insert("owner_slot_released", false);
        assert!(slot_release_origin(&migrated, &receipt).is_err());
        migrated.insert("owner_slot_released", "true");
        assert!(slot_release_origin(&migrated, &receipt).is_err());
    }
}

#[test]
fn slot_release_preserves_exact_origin_and_first_acknowledgement_error() {
    use crate::sandbox::native_retire::RetirementReceipt;
    use crate::store::native_retirement_action::transaction::slot_release_origin;
    use crate::store::sandbox_transactions::ApplyError;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStoreError;

    let accepted = origin();
    let receipt = RetirementReceipt {
        sandbox_id: accepted.sandbox_id,
        owner: accepted.owner_id,
        op_id: accepted.op_id,
        op_fence: accepted.op_fence,
        accepted_at_ms: 1_000,
    };
    let fresh = doc! { "op_id": &receipt.op_id, "op_fence": receipt.op_fence as i64 };
    assert_eq!(slot_release_origin(&doc! {}, &receipt).unwrap(), fresh);
    assert_eq!(
        slot_release_origin(&doc! { "owner_slot_released": false }, &receipt).unwrap(),
        fresh
    );

    let mut lease = ActiveOpLease::successor(
        None,
        "original-provision".into(),
        MajorOpKind::ProvisionSandbox,
        "worker".into(),
        1_000,
    )
    .unwrap();
    lease.op_fence = 11;
    let mut stored = bson::serialize_to_document(&lease).unwrap();
    stored.insert("admitted_fence", 3_i64);
    let mut parent = doc! {
        "status": "failed",
        "owner_slot_released": true,
        "op_lease": stored,
        "record": { "work": { "next_fence": 30_i64 } },
    };
    let legacy = doc! { "op_id": "original-provision", "op_fence": 3_i64 };
    assert_eq!(slot_release_origin(&parent, &receipt).unwrap(), legacy);
    parent.insert("status", "retiring");
    parent.insert("owner_slot_release_origin", legacy.clone());
    parent.insert(
        "quota_release_acknowledgement",
        doc! { "op_id": "another-operation", "origin_fence": Bson::Null },
    );
    let corrupt = |row: &Document| match slot_release_origin(row, &receipt) {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message))) => message,
        _ => panic!("expected corrupt slot authority"),
    };
    assert_eq!(
        corrupt(&parent),
        "owner slot release authority is inconsistent"
    );
    parent.insert(
        "quota_release_acknowledgement",
        doc! { "op_id": "original-provision", "origin_fence": Bson::Null },
    );
    assert_eq!(corrupt(&parent), "invalid integer field origin_fence");
    parent.insert(
        "quota_release_acknowledgement",
        doc! { "op_id": "original-provision", "origin_fence": 3_i32 },
    );
    assert_eq!(slot_release_origin(&parent, &receipt).unwrap(), legacy);
}
