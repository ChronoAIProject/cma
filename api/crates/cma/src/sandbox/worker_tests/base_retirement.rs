use crate::store::outbox_debts::DebtOriginExt as _;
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

fn due_retired_fixture(at: &str) -> Sandbox {
    let mut sandbox = crate::store::MongoSandboxStore::retained_pause_fixture_sandbox();
    sandbox.status = SandboxStatus::Retired;
    sandbox.runtime = None;
    sandbox.lifecycle.home = None;
    sandbox.credential.delivered = false;
    sandbox.credential.current = None;
    sandbox.retired_at = Some(at.into());
    sandbox.purge_after = Some(at.into());
    sandbox.work = SandboxWorkState::settled(at.into());
    sandbox
}

#[tokio::test]
async fn retirement_keeps_revoke_debt_until_custody_is_deleted() {
    use layer2_core::sandbox::store::{SandboxStore, SandboxWorkerStore};

    let at = layer2_core::now_rfc3339();
    let mut retired = due_retired_fixture(&at);
    let store = InMemorySandboxStore::default();
    let custody = MemoryCredentials::new(ActionLog::default());
    let key = "provider-key-1";
    let original = custody.issue(&retired, 1, stamp_time(&at)).await.unwrap();
    assert_eq!(original.authority.provider_key_id, key);
    custody.issue(&retired, 2, stamp_time(&at)).await.unwrap();
    custody.fail_forgets(1);
    retired.credential.queue_revoke(key.into(), at.clone());
    assert_eq!(retired.credential.revoke_debt.len(), 1);
    store.create_sandbox(retired.clone()).await.unwrap();
    // A provider receipt ends the external effect. The aggregate retains
    // its original debt until the independent custody settlement commits.
    fenced_mongo::verify_key_retirement_retry(&retired.owner, key).await;
    assert!(matches!(
        custody.forget_provider(&retired.id, key).await,
        Err(CredentialError::Unavailable(_))
    ));
    assert!(custody.material(&retired.id, 1).await.unwrap().is_some());
    assert_eq!(
        store
            .purge_sandbox(&retired.id, retired.revision, &at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&retired.id).await.unwrap(),
        Some(retired.clone())
    );
    custody.forget_provider(&retired.id, key).await.unwrap();
    assert!(custody.material(&retired.id, 1).await.unwrap().is_none());
    assert!(custody.material(&retired.id, 2).await.unwrap().is_some());
}

#[tokio::test]
async fn custody_that_appears_after_the_grace_check_blocks_purge_until_revoked() {
    use layer2_core::sandbox::store::{SandboxStore, SandboxWorkerStore};

    let now = SystemTime::now();
    let due_at = rfc3339_at(now);
    let before = rfc3339_at(now - Duration::from_secs(1));
    let store = InMemorySandboxStore::default();
    let due = due_retired_fixture(&due_at);
    store.create_sandbox(due.clone()).await.unwrap();
    assert_eq!(
        store.purge_sandbox(&due.id, due.revision, &before).await,
        Err(SandboxStoreError::Conflict)
    );

    let mut late = due.clone();
    let key = "fixture-late-provider-key";
    late.credential.queue_revoke(key.into(), due_at.clone());
    late.credential.queue_revoke(key.into(), due_at.clone());
    assert_eq!(late.credential.revoke_debt.len(), 1);
    late.revision += 1;
    store
        .save_sandbox(due.revision, late.clone())
        .await
        .unwrap();
    for revision in [due.revision, late.revision] {
        assert_eq!(
            store.purge_sandbox(&due.id, revision, &due_at).await,
            Err(SandboxStoreError::Conflict)
        );
    }
    assert_eq!(
        store.get_sandbox(&due.id).await.unwrap(),
        Some(late.clone())
    );
    fenced_mongo::verify_key_retirement_retry(&late.owner, key).await;

    // Model the aggregate after exact custody settlement. The registered
    // replica-set test drives supplemental discovery and the commit itself.
    let mut settled = late.clone();
    assert_eq!(
        settled.credential.revoke_debt.remove(0).provider_key_id,
        key
    );
    settled.revision += 1;
    assert!(settled.credential.revoke_debt.is_empty());
    assert_eq!(settled.status, SandboxStatus::Retired);
    assert!(settled.in_flight_operation().is_none());
    assert_eq!(
        settled.purge_after.as_deref(),
        Some(settled.work.ready_at.as_str())
    );
    store
        .save_sandbox(late.revision, settled.clone())
        .await
        .unwrap();
    assert_eq!(
        store.purge_sandbox(&due.id, due.revision, &due_at).await,
        Err(SandboxStoreError::Conflict)
    );
    store
        .purge_sandbox(&due.id, settled.revision, &due_at)
        .await
        .unwrap();
    assert!(store.get_sandbox(&due.id).await.unwrap().is_none());
}

#[path = "base_retirement/fenced_mongo.rs"]
mod fenced_mongo;
