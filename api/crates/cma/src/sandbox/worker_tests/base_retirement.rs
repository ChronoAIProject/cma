use super::*;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};

#[derive(Debug, PartialEq)]
pub(super) struct RetirementSnapshot {
    pub parent: Document,
    pub quota: Option<Document>,
    pub debts: Vec<Document>,
    pub hierarchy: BTreeMap<&'static str, Vec<Document>>,
}

pub(super) async fn retirement_snapshot(
    database: &mongodb::Database,
    sandbox: &Sandbox,
) -> RetirementSnapshot {
    let mut session = database.client().start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(mongodb::options::ReadConcern::snapshot())
        .await
        .unwrap();

    let parent = database
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": sandbox.id.as_str() })
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    let quota = database
        .collection::<Document>("sandbox_admissions")
        .find_one(doc! { "_id": sandbox.owner.as_str() })
        .session(&mut session)
        .await
        .unwrap();
    let mut hierarchy: BTreeMap<&str, Vec<Document>> = BTreeMap::new();
    for collection in [
        "agents",
        "workspaces",
        "worktrees",
        "agent_commands",
        "outbox_debts",
    ] {
        let filter = if collection == "agent_commands" {
            let agent_ids: Vec<_> = hierarchy["agents"]
                .iter()
                .map(|agent| agent.get_str("_id").unwrap())
                .collect();
            doc! { "agent_id": { "$in": agent_ids } }
        } else {
            doc! { "sandbox_id": sandbox.id.as_str() }
        };
        let mut cursor = database
            .collection::<Document>(collection)
            .find(filter)
            .sort(doc! { "_id": 1 })
            .session(&mut session)
            .await
            .unwrap();
        let rows = cursor.stream(&mut session).try_collect().await.unwrap();
        hierarchy.insert(collection, rows);
    }
    session.abort_transaction().await.unwrap();
    RetirementSnapshot {
        parent,
        quota,
        debts: hierarchy.remove("outbox_debts").unwrap(),
        hierarchy,
    }
}

pub(super) async fn exercise_retirement_mint_reservation() {
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin, PreparedMintIdentity};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::CompensationDebtKind::CredentialRevoke;
    use mongodb::bson::{doc, Document};

    const NOW: i64 = 1_800_000_000_000;
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let database = client.database(&format!(
        "b5_mint_preemption_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let parents = database.collection::<Document>("sandboxes");
    let debts = database.collection::<Document>("outbox_debts");

    for (reserved, skipped) in [(false, 1_u64), (true, 2_u64)] {
        let mut sandbox = harness.create().await;
        sandbox.name = format!("b5-mint-reservation-{skipped}");
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let filter = doc! { "_id": sandbox.id.as_str() };
        let lease = ActiveOpLease::successor(
            None,
            "test-original-provision".into(),
            MajorOpKind::ProvisionSandbox,
            "test-provisioner".into(),
            NOW - 1,
        )
        .unwrap();
        let lease_doc = mongodb::bson::serialize_to_document(&lease).unwrap();
        parents
            .update_one(filter.clone(), doc! { "$set": { "op_lease": &lease_doc } })
            .await
            .unwrap();
        let origin = Origin {
            resource: DebtResource::Sandbox(sandbox.id.clone()),
            sandbox_id: sandbox.id.clone(),
            owner_id: sandbox.owner.clone(),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            write_fence: lease.op_fence,
        };
        let writer = store.outbox_debts();
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let guard = writer
            .put_guard(
                &mut session,
                &origin,
                &origin.key_tree().credential_issuance_key(),
                NOW,
            )
            .await
            .unwrap();
        if reserved {
            writer
                .record_mint_dispatch_intent(
                    &mut session,
                    &guard,
                    &PreparedMintIdentity {
                        provider_identity: "a".repeat(64),
                        request_digest: "b".repeat(64),
                    },
                )
                .await
                .unwrap();
        }
        session.commit_transaction().await.unwrap();

        for fence in 2..=1 + skipped {
            let key = cma_service_migrations::atomic_lifecycle::debt_key(
                sandbox.id.as_str(),
                CredentialRevoke.as_str(),
                fence,
            );
            debts
                .insert_one(doc! {
                    "_id": &key, "debt_key": &key, "sandbox_id": sandbox.id.as_str(),
                    "owner_id": sandbox.owner.as_str(), "kind": CredentialRevoke.as_str(),
                    "op_fence": i64::try_from(fence).unwrap(), "status": "pending",
                    "payload": { "legacy_provider_key_ids": [format!("migrated-key-{fence}")] },
                    "attempts": 0_i32, "next_attempt_at_ms": NOW, "created_at_ms": NOW,
                    "shard_id": i32::from(origin.shard_id()),
                })
                .await
                .unwrap();
        }
        let request = RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: "test-retirement",
            member: "test-retirer",
            now_ms: NOW,
        };
        let guard_filter = doc! { "_id": &guard.debt_key };
        let before = debts.find_one(guard_filter.clone()).await.unwrap().unwrap();
        parents
            .update_one(
                filter.clone(),
                doc! { "$set": { "credential_issuance_fence": 1_i64 } },
            )
            .await
            .unwrap();
        if !reserved {
            let before_marker = retirement_snapshot(&database, &sandbox).await;
            let events = store.sandbox_events(&sandbox.id, 0, 50).await.unwrap();
            assert!(matches!(
                store
                    .seal_retirement_with_wake(&request, |_, _| panic!("refused seal woke outbox"))
                    .await,
                Err(SandboxStoreError::Corrupt(detail))
                    if detail == "retirement credential issuance fence has no original intent"
            ));
            assert_eq!(
                retirement_snapshot(&database, &sandbox).await,
                before_marker
            );
            assert_eq!(
                store.sandbox_events(&sandbox.id, 0, 50).await.unwrap(),
                events
            );
            parents
                .update_one(
                    filter.clone(),
                    doc! { "$unset": { "credential_issuance_fence": "" } },
                )
                .await
                .unwrap();
        }
        if reserved {
            parents
                .update_one(
                    filter.clone(),
                    doc! { "$set": { "op_lease.op_id": "test-stale-predecessor" } },
                )
                .await
                .unwrap();
            assert!(store.seal_retirement(&request).await.is_err());
            assert_eq!(
                debts.find_one(guard_filter.clone()).await.unwrap(),
                Some(before.clone())
            );
            let rolled_back = parents.find_one(filter.clone()).await.unwrap().unwrap();
            assert_eq!(rolled_back.get_str("status").unwrap(), "provisioning");
            assert!(!rolled_back.contains_key("retirement_preemption"));
            assert!(!rolled_back.contains_key("retirement_seal"));
            parents
                .update_one(filter.clone(), doc! { "$set": { "op_lease": &lease_doc } })
                .await
                .unwrap();
        }
        let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap()
        else {
            panic!("expected retirement to seal with its original mint guard");
        };
        assert_eq!(receipt.op_fence, 2 + skipped);
        let saved = parents.find_one(filter).await.unwrap().unwrap();
        let proof = saved.get_document("retirement_preemption").unwrap();
        assert_eq!(proof.get_str("predecessor_op_id").unwrap(), lease.op_id);
        assert_eq!(proof.get_i64("predecessor_write_fence").unwrap(), 1);
        assert_eq!(proof.get_str("retire_op_id").unwrap(), receipt.op_id);
        assert_eq!(
            proof.get_i64("retire_fence").unwrap(),
            i64::try_from(receipt.op_fence).unwrap()
        );
        assert_eq!(
            proof.get_array("reserved_debts").unwrap().len(),
            skipped as usize
        );
        let settled = debts.find_one(guard_filter).await.unwrap().unwrap();
        assert_eq!(settled.get_str("status").unwrap(), "settled");
        assert_eq!(settled.get("payload"), before.get("payload"));
        let successor = debts.find_one(doc! {
            "sandbox_id": sandbox.id.as_str(), "op_id": request.op_id, "kind": CredentialRevoke.as_str(),
        }).await.unwrap();
        assert_eq!(successor.is_some(), reserved);
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Replayed(receipt)
        );
    }
    database.drop().await.unwrap();
}

#[path = "base_retirement/fenced_mongo.rs"]
mod fenced_mongo;
