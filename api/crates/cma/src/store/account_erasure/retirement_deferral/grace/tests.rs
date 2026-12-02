use crate::agent_manager::shard_router::DispatchRouting;
use crate::auth::persistence::SecretValue;
use crate::sandbox::{
    native_retire::{RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication},
    worker::{
        ProfileWorkspaceProvisioner, SandboxDependencyError, SandboxWorker, SandboxWorkerConfig,
        SandboxWorkerDependencies,
    },
    CredentialIssuance, CredentialMaterial, IssuanceIdentity, IssuanceState, LiveAgentRegistry,
    UnavailableSandboxCredentials,
};
use crate::store::account_erasure::retirement_deferral::{
    supplemental_debt_key, SUPPLEMENT, SUPPLEMENT_KEYS,
};
use crate::store::durability::majority_collection;
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, OutboxDebtStore, WriteDisposition};
use crate::store::sandbox_credentials::{self, SANDBOX_CREDENTIALS};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::profiles::WorkspaceProfileRef;
use layer2_core::sandbox::{
    store::SandboxStore, AgentOperationService, DurableAgentUpdateRecorder, Sandbox,
    SandboxCredentialAuthority, SandboxCredentialSource, SandboxPolicy, SandboxStatus,
};
use layer2_core::OutboxStatus;
use layer3_adapter::{
    codex::{CodexAdapter, CodexSandboxSpec},
    RuntimeHandle,
};
use mongodb::bson::{self, doc, DateTime, Document};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

struct NoWorkspace;

#[async_trait::async_trait]
impl ProfileWorkspaceProvisioner for NoWorkspace {
    async fn create_profile_workspace(
        &self,
        _: &Sandbox,
        _: &RuntimeHandle,
        _: &WorkspaceProfileRef,
        _: u16,
        _: &str,
    ) -> Result<(), SandboxDependencyError> {
        unreachable!("purge cannot create a Workspace")
    }
}

fn retirement_worker(store: Arc<MongoSandboxStore>) -> Arc<SandboxWorker> {
    let registry = Arc::new(LiveAgentRegistry::default());
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let worker = SandboxWorker::new(
        SandboxWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(adapter),
            credentials: Arc::new(UnavailableSandboxCredentials),
            workspaces: Arc::new(NoWorkspace),
            registry: registry.clone(),
            operations: AgentOperationService::new(store.clone(), registry),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
        },
        SandboxWorkerConfig::new(
            "fixture-member",
            "test",
            "fixture",
            SandboxPolicy::default(),
        ),
    );
    worker.install_sealed_retirements(store).unwrap();
    worker
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn numbered_grace_sweep_counts_only_the_purge_after_supplemental_settlement() {
    let (db, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let mut tx = db.client().start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut tx)
        .await
        .unwrap();
    crate::store::work_schema::floor::retain(&store, &mut tx)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    let entry = store
        .seed_native_retirement_fixture("sbx_grace_late_key")
        .await;
    let parent = store.get_sandbox(&entry.sandbox_id).await.unwrap().unwrap();
    store
        .seed_b5_owned_route(&db, &parent, "grace-key", "c")
        .await;
    let now_ms = DateTime::now().timestamp_millis();
    let at = layer2_core::now_rfc3339();
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement(&RetireRequest {
            sandbox_id: &parent.id,
            owner: &parent.owner,
            op_id: "fixture-grace-retirement",
            member: "fixture-retirer",
            now_ms,
        })
        .await
        .unwrap()
    else {
        panic!("the original retirement must seal");
    };
    let debts = majority_collection::<Document>(&db, OUTBOX_DEBTS);
    debts.update_many(
        doc! {"sandbox_id": parent.id.as_str(), "status":"pending"},
        doc! {"$set": {"status": "settled", "settlement": {"at_ms": now_ms, "evidence_id": "fixture-primary-settled"}}},
    ).await.unwrap();
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert!(matches!(
        store
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let id = doc! {"_id": parent.id.as_str()};
    let parents = majority_collection::<Document>(&db, "sandboxes");
    let intent = CredentialIssuance {
        operation_id: "b".repeat(64),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        generation: 2,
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
    majority_collection::<Document>(&db, sandbox_credentials::issuance::COLLECTION)
        .insert_one(doc! {
            "_id": parent.id.as_str(), "document_schema_version": 1_i64,
            "record": bson::serialize_to_bson(&intent).unwrap(),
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
    let key = "fixture-grace-provider-key";
    MongoSandboxCredentialStore::open_maintenance_fixture(db.client(), db.name())
        .await
        .seed_managed_material_fixture(&CredentialMaterial {
            source: SandboxCredentialSource::Managed,
            github_route: None,
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            authority: SandboxCredentialAuthority {
                generation: 2,
                provider_key_id: key.into(),
                provider_state_version: 2,
                issued_at: at,
                expires_at: "2099-01-01T00:00:00Z".into(),
                grant_fingerprint: "e".repeat(64),
            },
            value: SecretValue::new("fixture-only".into()),
        })
        .await;
    let before = parents.find_one(id.clone()).await.unwrap().unwrap();
    let store = Arc::new(store);
    let worker = retirement_worker(store.clone());
    let routing = DispatchRouting::fixture();
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    let observed = parents.find_one(id.clone()).await.unwrap().unwrap();
    for field in [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "purge_after",
    ] {
        assert_eq!(observed.get(field), before.get(field));
    }
    assert_eq!(
        observed.get_str("status").unwrap(),
        SandboxStatus::Retired.as_str()
    );
    let supplemental = doc! {"sandbox_id": parent.id.as_str(), SUPPLEMENT: {"$exists": true}};
    assert_eq!(
        debts.count_documents(supplemental.clone()).await.unwrap(),
        1
    );
    let debt = debts.find_one(supplemental).await.unwrap().unwrap();
    let debt_key = supplemental_debt_key(&debt).unwrap().unwrap();
    assert_eq!(
        observed.get_array(SUPPLEMENT_KEYS).unwrap(),
        &[bson::Bson::String(debt_key.clone())]
    );

    let outbox = OutboxDebtStore::new(&db);
    let now = DateTime::now().timestamp_millis();
    let candidate = outbox
        .due_in(
            &[layer2_core::sandbox_shard_id(parent.id.as_str())],
            now,
            10,
        )
        .await
        .unwrap()
        .into_iter()
        .find(|debt| debt.debt_key == debt_key)
        .unwrap();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(&candidate, "fixture-revoker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the deferred key should be claimable");
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-late-key-revoked".into()
                },
                now,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert!(majority_collection::<Document>(&db, SANDBOX_CREDENTIALS)
        .find_one(doc! {"sandbox_id": parent.id.as_str()})
        .await
        .unwrap()
        .is_none());

    let claimed = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let expires_at = &claimed.work.lease.as_ref().unwrap().expires_at;
    let timeout = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(expires_at).unwrap());
    if let Ok(wait) = timeout.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait + Duration::from_millis(10)).await;
    }
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );
    assert!(parents.find_one(id).await.unwrap().is_none());
    assert!(debts
        .find_one(doc! {"_id": debt_key, "status": "settled"})
        .await
        .unwrap()
        .is_some());
    db.drop().await.unwrap();
}
