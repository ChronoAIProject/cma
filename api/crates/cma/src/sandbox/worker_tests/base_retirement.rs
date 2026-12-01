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

#[tokio::test]
async fn delete_cleans_snapshots_before_retirement_and_preserves_history_until_grace() {
    let grace = Duration::from_secs(60);
    let harness = Harness::new(Vec::new(), 0, grace).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let deleter = caller("owner", [Capability::DeleteOwnSandbox]);
    let retiring = harness.service.delete(&deleter, &active.id).await.unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);

    for _ in 0..4 {
        harness.run(&created.id, now).await;
    }
    let retired = harness.stored(&created.id).await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.credential.current.is_none());
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.in_flight_operation().is_none());
    assert_eq!(
        retired.purge_after.as_deref(),
        Some(retired.work.ready_at.as_str())
    );
    assert_eq!(retired.purge_after, Some(rfc3339_at(now + grace)));
    assert_eq!(
        harness.actions.snapshot(),
        ["mint:1", "stop-agents", "revoke:provider-key-1"]
    );
    assert!(!harness.worker.run_one(&created.id, now).await.unwrap());
    assert!(!harness
        .store
        .sandbox_events(&created.id, 0, 50)
        .await
        .unwrap()
        .is_empty());

    let purge_at = now + grace;
    harness.run(&created.id, purge_at).await;
    harness.run(&created.id, purge_at).await;
    assert!(harness
        .store
        .get_sandbox(&created.id)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        harness.actions.snapshot(),
        ["mint:1", "stop-agents", "revoke:provider-key-1"]
    );
    assert!(harness
        .store
        .list_sandboxes(&SubjectId::new("owner"), &PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

pub(super) async fn exercise_retirement_policy(store: crate::store::MongoSandboxStore) {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};

    let store = Arc::new(store);
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap());
    store.create_sandbox(created.clone()).await.unwrap();
    let outcome = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &created.id,
            owner: &created.owner,
            op_id: "retire-policy-fixture",
            member: "live-policy-worker",
            now_ms,
        })
        .await
        .unwrap();
    assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
    let sealed = store.get_sandbox(&created.id).await.unwrap().unwrap();
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    assert!(sealed.purge_after.is_none());

    let source = Arc::new(MutablePolicy(Mutex::new(harness.policy.clone())));
    let worker = harness.worker_with_policy_source(
        "live-policy-worker",
        harness.credentials.clone(),
        Duration::from_secs(60),
        source.clone(),
    );
    worker.install_sealed_retirements(store.clone()).unwrap();
    source
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retention_grace = Duration::from_secs(120);
    assert_eq!(
        worker
            .run_due_in(now, &DispatchRouting::fixture())
            .await
            .unwrap(),
        1
    );
    let retired = store.get_sandbox(&created.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert_eq!(
        retired.purge_after,
        Some(rfc3339_at(now + Duration::from_secs(120)))
    );
}

#[tokio::test]
async fn failed_retirement_revocation_is_durable_debt_and_retried() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    harness.credentials.fail_revokes(1);
    harness
        .service
        .delete(&caller("owner", [Capability::DeleteOwnSandbox]), &active.id)
        .await
        .unwrap();

    for _ in 0..2 {
        harness.run(&created.id, now).await;
    }
    let retiring_with_debt = harness.stored(&created.id).await;
    assert_eq!(retiring_with_debt.status, SandboxStatus::Retiring);
    assert_eq!(
        retiring_with_debt.in_flight_operation().unwrap().op_kind,
        MajorOpKind::RetireSandbox
    );
    assert_eq!(retiring_with_debt.credential.revoke_debt.len(), 1);
    assert_eq!(
        harness.actions.snapshot(),
        ["mint:1", "stop-agents", "revoke:provider-key-1"]
    );
    assert!(retiring_with_debt.runtime.is_some());
    assert!(retiring_with_debt.purge_after.is_none());
    assert!(!harness.worker.run_one(&created.id, now).await.unwrap());
    let retry = stamp_time(&retiring_with_debt.work.ready_at);
    for _ in 0..3 {
        harness.run(&created.id, retry).await;
    }
    let settled = harness.stored(&created.id).await;
    assert!(settled.credential.revoke_debt.is_empty());
    assert_eq!(settled.status, SandboxStatus::Retired);
    assert!(settled.in_flight_operation().is_none());
    assert_eq!(
        settled.purge_after.as_deref(),
        Some(settled.work.ready_at.as_str())
    );
    assert_eq!(
        harness.actions.snapshot(),
        [
            "mint:1",
            "stop-agents",
            "revoke:provider-key-1",
            "revoke:provider-key-1"
        ]
    );
}

#[tokio::test]
async fn retirement_keeps_revoke_debt_until_custody_is_deleted() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let authority = active.credential.current.clone().unwrap();
    harness.credentials.restore(CredentialMaterial {
        source: Default::default(),
        github_route: None,
        sandbox_id: active.id.clone(),
        owner: active.owner.clone(),
        authority: authority.clone(),
        value: SecretValue::new("restored-custody".into()),
    });
    harness.credentials.fail_forgets(1);
    harness
        .service
        .delete(&caller("owner", [Capability::DeleteOwnSandbox]), &active.id)
        .await
        .unwrap();

    for _ in 0..2 {
        harness.run(&active.id, now).await;
    }
    let retired = harness.stored(&active.id).await;
    assert_eq!(retired.status, SandboxStatus::Retiring);
    assert!(retired.runtime.is_some());
    assert!(retired.purge_after.is_none());
    assert_eq!(retired.credential.revoke_debt.len(), 1);
    assert!(harness
        .credentials
        .material(&active.id, authority.generation)
        .await
        .unwrap()
        .is_some());

    let retry = stamp_time(&retired.work.ready_at);
    for _ in 0..3 {
        harness.run(&active.id, retry).await;
    }
    let settled = harness.stored(&active.id).await;
    assert!(settled.credential.revoke_debt.is_empty());
    assert_eq!(settled.status, SandboxStatus::Retired);
    assert!(settled.in_flight_operation().is_none());
    assert_eq!(
        settled.purge_after.as_deref(),
        Some(settled.work.ready_at.as_str())
    );
    assert!(harness
        .credentials
        .material(&active.id, authority.generation)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn custody_that_appears_after_the_grace_check_blocks_purge_until_revoked() {
    let grace = Duration::from_secs(60);
    let harness = Harness::new(Vec::new(), 0, grace).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    harness
        .service
        .delete(&caller("owner", [Capability::DeleteOwnSandbox]), &active.id)
        .await
        .unwrap();
    for _ in 0..4 {
        harness.run(&active.id, now).await;
    }

    let purge_at = now + grace;
    harness.run(&active.id, purge_at).await;
    let due = harness.stored(&active.id).await;
    assert_eq!(due.status, SandboxStatus::Retired);
    assert_eq!(
        due.purge_after.as_deref(),
        Some(rfc3339_at(purge_at).as_str())
    );
    assert!(due.credential.revoke_debt.is_empty());
    harness.credentials.restore(CredentialMaterial {
        source: Default::default(),
        github_route: None,
        sandbox_id: active.id.clone(),
        owner: active.owner.clone(),
        authority: layer2_core::sandbox::SandboxCredentialAuthority {
            generation: 2,
            provider_key_id: "late-provider-key".into(),
            provider_state_version: 2,
            issued_at: rfc3339_at(purge_at),
            expires_at: rfc3339_at(purge_at + Duration::from_secs(3_600)),
            grant_fingerprint: "b".repeat(64),
        },
        value: SecretValue::new("late-custody".into()),
    });

    harness.run(&active.id, purge_at).await;
    let deferred = harness.stored(&active.id).await;
    assert_eq!(deferred.status, SandboxStatus::Retired);
    assert_eq!(deferred.purge_after, due.purge_after);
    assert_eq!(deferred.credential.revoke_debt.len(), 1);
    assert!(!harness
        .actions
        .snapshot()
        .iter()
        .any(|action| action.as_str() == "purge-checkpoints"));

    harness.run(&active.id, purge_at).await;
    harness.run(&active.id, purge_at).await;
    harness.run(&active.id, purge_at).await;
    assert!(harness
        .store
        .get_sandbox(&active.id)
        .await
        .unwrap()
        .is_none());
    assert!(harness
        .actions
        .snapshot()
        .contains(&"revoke:late-provider-key".into()));
}
