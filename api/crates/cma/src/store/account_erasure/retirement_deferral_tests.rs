use super::*;
use crate::{
    auth::persistence::SecretValue,
    sandbox::{
        native_retire::{RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication},
        CredentialIssuance, CredentialMaterial,
    },
    store::{
        account_erasure::sandbox_claims::erase_sandbox_page,
        outbox_debts::{
            AttemptResult, ClaimOutcome, DebtPayload, OutboxDebtStore, WriteDisposition,
        },
        MongoSandboxCredentialStore,
    },
};
use futures_util::TryStreamExt as _;
use layer2_core::{
    sandbox::{store::SandboxStore, SandboxCredentialAuthority},
    OutboxStatus,
};
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn late_managed_key_commits_one_supplemental_debt_before_removal() {
    for erasure in [false, true] {
        prove_deferral_then_removal(erasure).await;
    }
}

async fn prove_deferral_then_removal(erasure: bool) {
    let (db, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut tx = db.client().start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut tx)
        .await
        .unwrap();
    crate::store::work_schema::floor::retain(&store, &mut tx)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    let member = store
        .seed_native_retirement_fixture("sbx_late_credential")
        .await;
    let original = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    store
        .seed_b5_owned_route(&db, &original, "late-key", "c")
        .await;

    let now_ms = DateTime::now().timestamp_millis();
    let at = layer2_core::now_rfc3339();
    let id = doc! {"_id": original.id.as_str()};
    let parents = majority_collection::<Document>(&db, "sandboxes");
    let intents = majority_collection::<Document>(&db, sandbox_credentials::issuance::COLLECTION);
    let intent = |generation| CredentialIssuance {
        operation_id: if generation == 1 {
            "a".repeat(64)
        } else {
            "b".repeat(64)
        },
        sandbox_id: original.id.clone(),
        owner: original.owner.clone(),
        generation,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "c".repeat(64),
            request_digest: "d".repeat(64),
        },
        owner_authority: None,
        original_holder: "fixture-issuer".into(),
        original_fence: 1,
        created_at: at.clone(),
        next_check_at: at.clone(),
        state: IssuanceState::Accepted,
    };
    intents
        .insert_one(doc! {
            "_id": original.id.as_str(), "document_schema_version": 1_i64,
            "record": bson::serialize_to_bson(&intent(1)).unwrap(),
        })
        .await
        .unwrap();
    parents
        .update_one(
            id.clone(),
            doc! {"$set": {"credential_issuance_fence": 1_i64}},
        )
        .await
        .unwrap();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &original.id,
            owner: &original.owner,
            op_id: "fixture-original-retirement",
            member: "fixture-retirer",
            now_ms,
        })
        .await
        .unwrap()
    else {
        panic!("the original retirement must seal its three obligations");
    };
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let debts = majority_collection::<Document>(&db, OUTBOX_DEBTS);
    let family = doc! {"sandbox_id": original.id.as_str()};
    let original_keys = debts
        .find(family.clone())
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    assert_eq!(original_keys.len(), 3);
    // Supply the three original external receipts to the guarded B5 publisher.
    for debt in &original_keys {
        debts.update_one(
            doc! {"_id": &debt["_id"]},
            doc! {"$set": {
                "status": "settled",
                "settlement": {"at_ms": now_ms, "evidence_id": format!("fixture-{}", debt.get_str("kind").unwrap())},
            }},
        ).await.unwrap();
    }
    let originals = debts
        .find(family.clone())
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    let grace = Duration::from_secs(60);
    let RetirementPublication::Retired { purge_after } = store
        .publish_retirement(&target, now_ms, grace)
        .await
        .unwrap()
    else {
        panic!("the original retirement must reach Retired");
    };
    let retired = store.get_sandbox(&original.id).await.unwrap().unwrap();
    let mut before = parents.find_one(id.clone()).await.unwrap().unwrap();
    if erasure {
        parents.update_one(id.clone(), doc! {"$set": {
            "quota_release_acknowledgement": {
                "op_id": &receipt.op_id, "origin_fence": i64::try_from(receipt.op_fence).unwrap(),
            },
        }}).await.unwrap();
        before = parents.find_one(id.clone()).await.unwrap().unwrap();
    }
    assert!(store
        .check_retirement_removal(&target, Some(&purge_after))
        .await
        .unwrap());
    let key = "fixture-late-provider-key";
    let connection = "fixture-issued-connection";
    let route = layer3_adapter::GithubCredentialRoute {
        service_id: connection.into(),
        catalog_id: "fixture-connection-catalog".into(),
        other_services: Vec::new(),
        repository_scope: None,
    };
    let source = SandboxCredentialSource::ManagedConnection {
        initial: layer2_core::sandbox::InitialServiceConnection {
            selection: layer2_core::sandbox::ServiceConnectionSelection {
                service: layer2_core::ServiceId::new(crate::trigger::GITHUB_SERVICE),
                connection_id: connection.into(),
            },
            requirement:
                layer2_core::sandbox::RepositoryCredentialRequirement::PublicRepositoryWrite,
            repository: "fixture/example".into(),
        },
    };
    let custody =
        MongoSandboxCredentialStore::open_maintenance_fixture(db.client(), db.name()).await;
    custody
        .seed_managed_material_fixture(&CredentialMaterial {
            source,
            github_route: Some(route.clone()),
            sandbox_id: original.id.clone(),
            owner: original.owner.clone(),
            authority: SandboxCredentialAuthority {
                generation: 2,
                provider_key_id: key.into(),
                provider_state_version: 2,
                issued_at: at.clone(),
                expires_at: "2099-01-01T00:00:00Z".into(),
                grant_fingerprint: "e".repeat(64),
            },
            value: SecretValue::new("fixture-only".into()),
        })
        .await;
    let materials = majority_collection::<Document>(&db, SANDBOX_CREDENTIALS);
    let material = materials
        .find_one(doc! {"sandbox_id": original.id.as_str(), "generation": 2_i64})
        .await
        .unwrap()
        .unwrap();
    assert!(!material.contains_key("source"));
    assert_eq!(
        material["github_route"],
        bson::serialize_to_bson(&route).unwrap()
    );
    let late = doc! {SUPPLEMENT: {"$exists": true}, "sandbox_id": original.id.as_str()};
    let remove = || async {
        if erasure {
            erase_sandbox_page(&db, id.clone())
                .await
                .map(|removed| removed == 1)
                .map_err(|error| error.to_string())
        } else {
            store
                .purge_sandbox_with_outcome(&original.id, retired.revision, &purge_after)
                .await
                .map(|outcome| outcome == PurgeOutcome::Purged)
                .map_err(|error| error.to_string())
        }
    };

    // The old issuance qualifies generation 1 only. The new owner/issuer
    // must be independently proved before creating an external obligation.
    let blocked = remove().await;
    if erasure {
        assert_eq!(blocked, Ok(false));
    } else {
        assert_eq!(blocked, Err(SandboxStoreError::Conflict.to_string()));
    }
    assert!(debts.find_one(late.clone()).await.unwrap().is_none());
    intents
        .update_one(
            id.clone(),
            doc! {"$set": {"record": bson::serialize_to_bson(&intent(2)).unwrap()}},
        )
        .await
        .unwrap();

    let material_id = doc! {"_id": &material["_id"]};
    for damage in [
        doc! {"owner": [original.owner.as_str()]},
        doc! {"sandbox_id": [original.id.as_str()]},
        doc! {"generation": [2_i64]},
        doc! {"generation": 2.0_f64},
    ] {
        materials
            .update_one(material_id.clone(), doc! {"$set": damage})
            .bypass_document_validation(true)
            .await
            .unwrap();
        let mut session = db.client().start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .unwrap();
        assert!(late_key(&db, &mut session, &retired)
            .await
            .unwrap()
            .is_none());
        session.abort_transaction().await.unwrap();
        materials
            .replace_one(material_id.clone(), material.clone())
            .await
            .unwrap();
    }
    let revocations = majority_collection::<Document>(&db, SANDBOX_CREDENTIAL_REVOCATIONS);
    let revocation_id = doc! {"_id": "fixture-unreadable-revocation"};
    revocations
        .insert_one(doc! {
            "_id": "fixture-unreadable-revocation",
            "sandbox_id": original.id.as_str(),
            "owner": [original.owner.as_str(), "foreign-owner"],
            "provider_key_id": key,
        })
        .bypass_document_validation(true)
        .await
        .unwrap();
    let mut session = db.client().start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    assert!(late_key(&db, &mut session, &retired)
        .await
        .unwrap()
        .is_none());
    session.abort_transaction().await.unwrap();
    assert_eq!(
        revocations
            .delete_one(revocation_id)
            .await
            .unwrap()
            .deleted_count,
        1
    );

    assert_eq!(remove().await, Ok(false));
    let debt = debts.find_one(late.clone()).await.unwrap().unwrap();
    let debt_key = debt.get_str("_id").unwrap();
    assert_eq!(
        supplemental_debt_key(&debt).unwrap().as_deref(),
        Some(debt_key)
    );
    assert_eq!(debt.get_str("status").unwrap(), "pending");
    assert_eq!(debt.get_str("op_id").unwrap(), receipt.op_id);
    assert_eq!(
        debt.get_i64("op_fence").unwrap(),
        i64::try_from(receipt.op_fence).unwrap()
    );
    assert_eq!(
        debt.get_document(SUPPLEMENT)
            .unwrap()
            .get_str("provider_key_id")
            .unwrap(),
        key
    );
    assert_eq!(
        debt.get_document(SUPPLEMENT)
            .unwrap()
            .get_i64("generation")
            .unwrap(),
        2
    );
    let [captured] = debt
        .get_document(AUTHORITY)
        .unwrap()
        .get_array("targets")
        .unwrap()
        .as_slice()
    else {
        panic!("the supplemental debt must bind one exact key");
    };
    assert_eq!(
        captured
            .as_document()
            .unwrap()
            .get_str("connection_ref")
            .unwrap(),
        connection
    );
    let mut substituted = debt.clone();
    let authority = substituted.get_document_mut(AUTHORITY).unwrap();
    authority.get_array_mut("targets").unwrap()[0]
        .as_document_mut()
        .unwrap()
        .get_document_mut("issuance")
        .unwrap()
        .insert("generation", 3_i64);
    assert!(supplemental_debt_key(&substituted).is_err());
    for (field, value, reason) in [
        (
            "source_guard",
            Bson::Array(vec![Bson::Null]),
            "supplemental retirement credential identity",
        ),
        (
            "payload",
            Bson::Document(doc! {"targets": []}),
            "supplemental retirement credential identity",
        ),
        (
            "debt_key",
            Bson::String("foreign-debt-key".into()),
            "supplemental retirement credential key",
        ),
    ] {
        let mut changed = debt.clone();
        changed.insert(field, value);
        assert!(
            matches!(supplemental_debt_key(&changed), Err(WriterError::Invalid(actual)) if actual == reason),
            "{field}",
        );
    }
    let after = parents.find_one(id.clone()).await.unwrap().unwrap();
    assert_eq!(
        after.get_array(SUPPLEMENT_KEYS).unwrap(),
        &[Bson::String(debt_key.into())]
    );
    for field in [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "purge_after",
        "record",
        "last_seq",
    ] {
        assert_eq!(after.get(field), before.get(field));
    }
    assert_eq!(debts.count_documents(late.clone()).await.unwrap(), 1);

    let (_, _, seal) = Seal::read_snapshot(&after).unwrap();
    let mut invalid_keys_session = db.client().start_session().await.unwrap();
    let key_value = Bson::String(debt_key.into());
    for (keys, expected) in [
        (
            Bson::Array(vec![key_value.clone(), key_value.clone()]),
            "duplicate supplemental retirement credentials",
        ),
        (
            Bson::Array(vec![key_value.clone(), key_value, Bson::Null]),
            "supplemental retirement credential key",
        ),
    ] {
        assert!(matches!(
            debt::supplements_are_settled(&db, &mut invalid_keys_session, &seal, &keys).await,
            Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(actual)))
                if actual == expected
        ));
    }

    // A second client sees the committed deferral. Purge replays the same
    // envelope and erasure waits for the already pending obligation.
    let replica = MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    assert_eq!(
        replica.get_sandbox(&original.id).await.unwrap(),
        Some(retired.clone())
    );
    assert_eq!(remove().await, Ok(false));
    assert_eq!(
        debts.find_one(late.clone()).await.unwrap(),
        Some(debt.clone())
    );
    for original in &originals {
        assert_eq!(
            debts
                .find_one(doc! {"_id": &original["_id"]})
                .await
                .unwrap(),
            Some(original.clone())
        );
    }

    assert_eq!(
        materials
            .delete_one(doc! {"sandbox_id": original.id.as_str(),
                "owner": original.owner.as_str(), "generation": 2_i64, "provider_key_id": key
            })
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let blocked = remove().await;
    if erasure {
        assert_eq!(blocked, Ok(false));
    } else {
        assert_eq!(blocked, Err(SandboxStoreError::Conflict.to_string()));
    }
    // The parent reference also blocks a missing result after local custody disappears.
    assert_eq!(
        debts
            .delete_one(doc! {"_id": debt_key})
            .await
            .unwrap()
            .deleted_count,
        1,
    );
    let missing = remove().await;
    if erasure {
        assert_eq!(missing, Ok(false));
    } else {
        assert_eq!(missing, Err(SandboxStoreError::Conflict.to_string()));
    }
    assert!(parents.find_one(id.clone()).await.unwrap().is_some());
    debts.insert_one(debt.clone()).await.unwrap();
    materials.insert_one(material).await.unwrap();
    let outbox = OutboxDebtStore::new(&db);
    let now = DateTime::now().timestamp_millis();
    let due = outbox
        .due_in(
            &[layer2_core::sandbox_shard_id(original.id.as_str())],
            now,
            32,
        )
        .await
        .unwrap();
    let [candidate] = due.as_slice() else {
        panic!("only the supplemental obligation should be due");
    };
    assert_eq!(candidate.debt_key, debt_key);
    assert_eq!(
        candidate.payload,
        DebtPayload::Credentials(vec![CredentialTarget::Key {
            provider_identity: "c".repeat(64),
            provider_key_id: key.into(),
        }])
    );
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(candidate, "fixture-revoker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the supplemental obligation should be claimable");
    };
    let evidence_id = "fixture-original-late-key-revoked";
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: evidence_id.into(),
                },
                now,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert!(materials
        .find_one(doc! {"sandbox_id": original.id.as_str()})
        .await
        .unwrap()
        .is_none());
    let qualified = debts
        .find_one(doc! {"_id": debt_key})
        .await
        .unwrap()
        .unwrap();
    let settlement = qualified.get_document("settlement").unwrap();
    assert_eq!(settlement.get_i64("at_ms").unwrap(), now);
    assert_eq!(settlement.get_str("evidence_id").unwrap(), evidence_id);
    let settled_parent = parents.find_one(id.clone()).await.unwrap().unwrap();
    for field in [
        "retirement_seal",
        "retirement_expected_debt_groups",
        SUPPLEMENT_KEYS,
    ] {
        assert_eq!(settled_parent.get(field), after.get(field));
    }
    let invalid_settlement = [
        doc! {"$inc": {"op_fence": 1_i64}},
        doc! {"$unset": {"settlement.at_ms": ""}},
        doc! {"$set": {"credential_issuance_authority.targets.0.issuance.generation": 3_i64}},
        doc! {"$set": {"settlement.reservation_finality": {"evidence_id": "fixture-wrong-family"}}},
        doc! {"$set": {"settlement.home_group_finality": []}},
        doc! {"$set": {"retirement_successor": {"key": "fixture-wrong-phase"}}},
    ];
    for damage in invalid_settlement {
        debts
            .update_one(doc! {"_id": debt_key}, damage)
            .await
            .unwrap();
        let damaged = debts
            .find_one(doc! {"_id": debt_key})
            .await
            .unwrap()
            .unwrap();
        assert!(!matches!(remove().await, Ok(true)));
        let parent = parents.find_one(id.clone()).await.unwrap().unwrap();
        assert_eq!(parent, settled_parent);
        assert_eq!(
            debts.find_one(doc! {"_id": debt_key}).await.unwrap(),
            Some(damaged)
        );
        debts
            .replace_one(doc! {"_id": debt_key}, qualified.clone())
            .await
            .unwrap();
    }
    let unrelated = "fixture-unsealed-retirement-debt";
    for (field, value) in [
        ("status", Some(Bson::Array(vec!["settled".into()]))),
        ("status", None),
        ("status", Some(Bson::Int64(2))),
        (
            "owner_id",
            Some(Bson::Array(vec![original.owner.as_str().into()])),
        ),
        (
            "sandbox_id",
            Some(Bson::Array(vec![original.id.as_str().into()])),
        ),
    ] {
        let mut damaged = qualified.clone();
        damaged.insert("_id", unrelated);
        damaged.insert("debt_key", unrelated);
        match value {
            Some(value) => {
                damaged.insert(field, value);
            }
            None => {
                damaged.remove(field);
            }
        }
        debts
            .insert_one(damaged.clone())
            .bypass_document_validation(true)
            .await
            .unwrap();
        let mut session = db.client().start_session().await.unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .unwrap();
        let result = qualify(&db, &mut session, &settled_parent, &retired).await;
        assert!(
            matches!(result, Ok(Removal::Blocked)),
            "damaged {field}: {result:?}"
        );
        session.abort_transaction().await.unwrap();
        if !erasure {
            assert_eq!(remove().await, Err(SandboxStoreError::Conflict.to_string()));
        }
        assert_eq!(
            parents.find_one(id.clone()).await.unwrap(),
            Some(settled_parent.clone())
        );
        assert_eq!(
            debts.find_one(doc! {"_id": unrelated}).await.unwrap(),
            Some(damaged)
        );
        assert_eq!(
            debts
                .delete_one(doc! {"_id": unrelated})
                .await
                .unwrap()
                .deleted_count,
            1
        );
    }
    if erasure {
        assert_eq!(erase_sandbox_page(&db, id.clone()).await.unwrap(), 1);
        assert!(replica.get_sandbox(&original.id).await.unwrap().is_none());
    } else {
        assert_eq!(
            replica
                .purge_sandbox_with_outcome(&original.id, retired.revision, &purge_after)
                .await
                .unwrap(),
            PurgeOutcome::Purged,
        );
        assert!(replica.get_sandbox(&original.id).await.unwrap().is_none());
    }
    assert_eq!(
        debts.find_one(doc! {"_id": debt_key}).await.unwrap(),
        Some(qualified),
    );
    for original in originals {
        assert_eq!(
            debts
                .find_one(doc! {"_id": &original["_id"]})
                .await
                .unwrap(),
            Some(original),
        );
    }
    db.drop().await.unwrap();
}
