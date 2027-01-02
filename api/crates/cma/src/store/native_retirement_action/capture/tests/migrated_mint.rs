use super::*;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore, SandboxStoreError};
use layer2_core::sandbox::{SandboxEventKind, SandboxStatus, TypedFailure};
use layer2_core::{sandbox_shard_id, SHARD_BUCKET_COUNT};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn marked_retirement_requires_valid_original_migrated_mint_evidence() {
    const NOW: i64 = 1_800_000_000_000;
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let database = client.database(&format!(
        "b5_migrated_mint_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let parents = database.collection::<Document>("sandboxes");
    let debts = database.collection::<Document>("outbox_debts");
    let kind = CompensationDebtKind::CredentialRevoke;

    for (sandbox_id, unobserved) in [("sbx_migrated_mint", false), ("sbx_unobserved_mint", true)] {
        let mut parent = crate::store::sandbox_mongo_integration_tests::sandbox(sandbox_id);
        parent.name = sandbox_id.into();
        parent.status = SandboxStatus::Failed;
        parent.failure = Some(TypedFailure {
            class: "fixture_failed_create".into(),
            detail: "fixture stopped during provisioning".into(),
        });
        parent.credential.current = None;
        parent.credential.key_generation = 0;
        parent.credential.delivered = false;
        parent.work.next_fence = 2;
        store.create_sandbox(parent.clone()).await.unwrap();
        let filter = doc! {"_id":parent.id.as_str()};
        let marked = parents
            .update_one(
                filter.clone(),
                doc! {
                    "$set": {"credential_issuance_fence":1_i64, "owner_slot_released":true},
                    "$unset": {"op_lease":""},
                },
            )
            .await
            .unwrap();
        assert_eq!(marked.matched_count, 1);
        let key = cma_service_migrations::atomic_lifecycle::debt_key(
            parent.id.as_str(),
            kind.as_str(),
            1,
        );
        let debt_filter = doc! {"_id":&key};
        let payload = if unobserved {
            doc! {"legacy_unobserved":true}
        } else {
            doc! {
                "mint_op_id":"original-mint",
                "provider_identity":"fixture-issuer",
                "request_digest":"a".repeat(64),
                "legacy_provider_key_ids":["original-provider-key"],
                "legacy_unobserved":false,
            }
        };
        let shard = sandbox_shard_id(parent.id.as_str());
        let migrated = doc! {
            "_id":&key, "debt_key":&key, "sandbox_id":parent.id.as_str(),
            "owner_id":parent.owner.as_str(), "kind":kind.as_str(), "op_fence":1_i64,
            "payload":payload, "status":"pending", "attempts":0_i32,
            "next_attempt_at_ms":NOW, "created_at_ms":NOW,
            "shard_id":i32::from(shard),
        };
        debts.insert_one(&migrated).await.unwrap();
        let request = RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "retire-migrated-mint",
            member: "fixture-member",
            now_ms: NOW,
        };
        let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        let scope = doc! {"sandbox_id":parent.id.as_str()};
        if !unobserved {
            let original = parents.find_one(filter.clone()).await.unwrap().unwrap();
            let mut damaged = original.clone();
            damaged.insert("owner_slot_released", Bson::Int32(1));
            let authority = origin();
            let mut session = client.start_session().await.unwrap();
            assert!(matches!(
                retirement_inventory(&store, &mut session, &damaged, &authority, None).await,
                Err(RetirementApplyError::Domain(SandboxStoreError::Corrupt(message)))
                    if message == "retirement owner slot release is malformed"
            ));

            let mut absent = original;
            absent.remove("owner_slot_released");
            let without_release =
                retirement_inventory(&store, &mut session, &absent, &authority, None).await;
            assert!(!matches!(
                without_release,
                Err(RetirementApplyError::Domain(SandboxStoreError::Corrupt(message)))
                    if message == "retirement owner slot release is malformed"
            ));

            let mut malformed = migrated.clone();
            malformed.insert("resource_id", Bson::Int32(1));
            debts
                .replace_one(debt_filter.clone(), &malformed)
                .await
                .unwrap();
            let mut woke = false;
            assert!(matches!(
                store
                    .seal_retirement_with_wake(&request, |_, _| woke = true)
                    .await,
                Err(SandboxStoreError::Corrupt(_))
            ));
            assert!(!woke);
            assert_eq!(
                store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
                events
            );
            debts
                .replace_one(debt_filter.clone(), &migrated)
                .await
                .unwrap();

            let snapshot = parents.find_one(filter.clone()).await.unwrap();
            for (field, value, expected) in [
                (
                    "payload.request_digest",
                    Bson::String("a".repeat(63)),
                    "prepared mint digest",
                ),
                (
                    "payload.legacy_provider_key_ids",
                    Bson::Array(vec![Bson::String(" ".into())]),
                    "empty or malformed identity",
                ),
                (
                    "payload.legacy_unobserved",
                    Bson::String("true".into()),
                    "historical issuance evidence",
                ),
                (
                    "shard_id",
                    Bson::Int32(i32::from((shard + 1) % SHARD_BUCKET_COUNT)),
                    "stored debt envelope",
                ),
                (
                    "claim_revision",
                    Bson::String("invalid".into()),
                    "stored debt claim metadata",
                ),
                (
                    "claim_revision",
                    Bson::Int64(i64::MAX),
                    "stored debt counters exhausted",
                ),
            ] {
                let mut malformed = migrated.clone();
                if let Some(payload_field) = field.strip_prefix("payload.") {
                    malformed
                        .get_document_mut("payload")
                        .unwrap()
                        .insert(payload_field, value);
                } else {
                    malformed.insert(field, value);
                }
                assert_eq!(
                    debts
                        .replace_one(debt_filter.clone(), &malformed)
                        .await
                        .unwrap()
                        .matched_count,
                    1
                );
                let mut wakes = 0;
                assert!(
                    matches!(
                        store.seal_retirement_with_wake(&request, |_, _| wakes += 1).await,
                        Err(SandboxStoreError::Corrupt(detail))
                            if detail == format!("outbox identity or payload is invalid: {expected}")
                    ),
                    "{field}"
                );
                assert_eq!(wakes, 0, "{field}");
                assert_eq!(parents.find_one(filter.clone()).await.unwrap(), snapshot);
                assert_eq!(
                    store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
                    events
                );
                assert_eq!(debts.count_documents(scope.clone()).await.unwrap(), 1);
                assert_eq!(
                    debts.find_one(debt_filter.clone()).await.unwrap(),
                    Some(malformed)
                );
            }
            assert_eq!(
                debts
                    .replace_one(debt_filter.clone(), &migrated)
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
        }
        let mut wakes = 0;
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement_with_wake(&request, |id, _| {
                assert_eq!(id, &parent.id);
                wakes += 1;
            })
            .await
            .unwrap()
        else {
            panic!("expected the original migrated mint to authorize the seal");
        };
        assert_eq!(wakes, 1);
        assert_eq!(receipt.op_fence, 2);
        assert_eq!(debts.count_documents(scope).await.unwrap(), 1);
        assert_eq!(debts.find_one(debt_filter).await.unwrap(), Some(migrated));
        let sealed = parents.find_one(filter).await.unwrap().unwrap();
        let groups: ExpectedDebtGroups = bson::deserialize_from_document(
            sealed
                .get_document("retirement_expected_debt_groups")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert_eq!(
            groups.credential,
            ExpectedDebtGroup::Debts {
                debts: vec![DebtRef {
                    key,
                    kind,
                    origin_fence: 1
                }]
            },
        );
        let history = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
        assert_eq!(&history[..events.len()], &events);
        assert_eq!(history.len(), events.len() + 1);
        assert_eq!(
            history.last().unwrap().kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Failed,
                to: SandboxStatus::Retiring
            },
        );
    }
    database.drop().await.unwrap();
}
