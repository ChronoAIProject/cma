use super::*;
use crate::store::native_cold_pool_retirements::tests::binding;
use crate::store::native_warm_pools::MongoNativeWarmPools;
use crate::store::sandbox_mongo_integration_tests::{sandbox, work_lease_deadline};
use crate::warm_pools::PoolTargetStore;
use layer2_core::sandbox::store::{
    ClaimedWork, SandboxStore, SandboxStoreError, SandboxWorkerStore, WorkAuthority,
};
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxWorkState, SandboxWorkStep};
use std::sync::Arc;

#[path = "allocation_retry_tests.rs"]
mod allocation_retry;

async fn stores() -> (Database, MongoNativePoolAdmission, MongoNativePoolAdmission) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_pool_admission_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let writer = MongoNativePoolAdmission::open(&db, "fixture", "ns", "deployment").unwrap();
    let collector = MongoNativePoolAdmission::open(&db, "fixture", "ns", "deployment").unwrap();
    (db, writer, collector)
}

fn allocation(binding: &NativePoolBinding) -> NativePoolAllocation<'_> {
    NativePoolAllocation {
        sandbox_id: "sbx_fixture",
        generation: 1,
        config_sha256: &binding.config_sha256,
    }
}

async fn claim_provisioning(store: &crate::store::MongoSandboxStore) -> Sandbox {
    let mut sandbox = sandbox("sbx_pool_admission");
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.credential.key_generation = 0;
    sandbox.credential.delivered = false;
    sandbox.credential.current = None;
    let now = layer2_core::now_rfc3339();
    sandbox.work = SandboxWorkState::new(SandboxWorkStep::ProvisionRuntime, now.clone());
    let id = sandbox.id.clone();
    store.create_sandbox(sandbox).await.unwrap();
    store
        .claim_sandbox_work(&id, "worker", now, work_lease_deadline())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_orders_selection_claim_and_retirement() {
    let (db, writer, collector) = stores().await;
    let binding = binding();
    let allocation = allocation(&binding);
    let selection = writer.reserve(&allocation).await.unwrap();
    assert!(!collector.close_for_retirement(&binding).await.unwrap());
    writer.selected(&selection, &binding).await.unwrap();
    assert!(!collector.close_for_retirement(&binding).await.unwrap());

    let claim = writer.reserve(&allocation).await.unwrap();
    writer
        .claimed(&allocation, &binding, Some(&claim))
        .await
        .unwrap();
    assert!(collector.close_for_retirement(&binding).await.unwrap());
    assert!(collector.retirement_closed(&binding).await.unwrap());
    assert!(writer.reserve(&allocation).await.is_err());

    // A retained, exact Claim can still be replayed after an external hold.
    writer.claimed(&allocation, &binding, None).await.unwrap();
    let mut replacement = binding.clone();
    replacement.uid = "different-pool".into();
    assert!(!collector.close_for_retirement(&replacement).await.unwrap());
    assert!(!collector.retirement_closed(&replacement).await.unwrap());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_keeps_prior_dispatch_after_retry_and_uid_change() {
    let (db, writer, collector) = stores().await;
    let binding = binding();
    let allocation = allocation(&binding);
    let uncertain = writer.reserve(&allocation).await.unwrap();
    let selection = writer.reserve(&allocation).await.unwrap();
    writer.selected(&selection, &binding).await.unwrap();

    let mut replacement = binding.clone();
    replacement.template_uid = "different-template".into();
    let claim = writer.reserve(&allocation).await.unwrap();
    writer
        .claimed(&allocation, &replacement, Some(&claim))
        .await
        .unwrap();
    assert!(!collector.close_for_retirement(&binding).await.unwrap());

    let retry = writer.reserve(&allocation).await.unwrap();
    writer
        .claimed(&allocation, &binding, Some(&retry))
        .await
        .unwrap();
    assert!(!collector.close_for_retirement(&binding).await.unwrap());
    let retained = writer
        .rows
        .find_one(doc! {"_id": &uncertain})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.get_str("state").unwrap(), "dispatched");
    assert!(writer
        .rows
        .find_one(doc! {"_id": selection})
        .await
        .unwrap()
        .is_none());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_first_write_race_has_one_winner() {
    let (db, writer, collector) = stores().await;
    let binding = binding();
    let allocation = allocation(&binding);
    let (permit, retirement) = tokio::join!(
        writer.reserve(&allocation),
        collector.close_for_retirement(&binding)
    );
    // A transaction write conflict can surface as a retryable store error.
    // Durable readback decides which side won before either starts provider I/O.
    if let Ok(permit) = permit {
        assert!(!retirement.unwrap_or(false));
        assert!(!collector.close_for_retirement(&binding).await.unwrap());
        writer.release(&permit).await.unwrap();
        assert!(collector.close_for_retirement(&binding).await.unwrap());
    } else {
        assert!(retirement.unwrap_or(false));
        assert!(writer.reserve(&allocation).await.is_err());
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_rejects_a_non_scalar_gate() {
    let (db, writer, collector) = stores().await;
    let binding = binding();
    let gate = writer.gate(&binding.config_sha256).unwrap();
    assert!(collector.close_for_retirement(&binding).await.unwrap());
    writer
        .rows
        .update_one(doc! {"_id":gate}, doc! {"$set":{"active":[0_i64]}})
        .await
        .unwrap();
    assert!(!collector.close_for_retirement(&binding).await.unwrap());
    assert!(!collector.retirement_closed(&binding).await.unwrap());
    assert!(writer.reserve(&allocation(&binding)).await.is_err());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_uses_the_worker_publication_session() {
    let (db, _, _) = stores().await;
    let store = crate::store::MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap()
        .with_renewable_work(true);
    let writer =
        MongoNativePoolAdmission::for_sandbox_store(&store, "fixture", "ns", "deployment").unwrap();
    let claimed = claim_provisioning(&store).await;
    let binding = binding();
    let allocation = NativePoolAllocation {
        sandbox_id: &claimed.id.0,
        ..allocation(&binding)
    };
    let authority = WorkAuthority::new(
        ClaimedWork::Sandbox(Box::new(claimed.clone())),
        tokio::time::Instant::now(),
    );
    crate::store::work_publication::scope(
        &store,
        authority.run(
            async {
                let permit = writer.reserve(&allocation).await.unwrap();
                writer.release(&permit).await.unwrap();
                Ok::<_, SandboxStoreError>(())
            },
            || async {
                store
                    .renew_sandbox_authority(
                        &claimed,
                        &layer2_core::now_rfc3339(),
                        &work_lease_deadline(),
                    )
                    .await
            },
        ),
    )
    .await
    .unwrap();
    let row = store
        .sandboxes
        .find_one(doc! {"_id": &claimed.id.0})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("work_publication_fence").unwrap(), 2);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_orders_zero_replica_target_publication_and_collection() {
    for target_first in [true, false] {
        let (db, writer, collector) = stores().await;
        let store = Arc::new(MongoNativeWarmPools::open(&db, "deployment").await.unwrap())
            .with_admission(Some(Arc::new(writer)));
        let mut target = crate::warm_pools::tests::target();
        target.plan.deployment = "deployment".into();
        target.target_replicas = 0;
        target.binding = None;
        let binding = binding();

        if target_first {
            store
                .insert_with_create_fence(target.clone())
                .await
                .unwrap();
            assert!(!collector.close_for_retirement(&binding).await.unwrap());
            assert!(store.find(&target.id).await.unwrap().is_some());
        } else {
            assert!(collector.close_for_retirement(&binding).await.unwrap());
            assert!(store
                .insert_with_create_fence(target.clone())
                .await
                .is_err());
            assert!(store.find(&target.id).await.unwrap().is_none());
            assert!(collector.retirement_closed(&binding).await.unwrap());
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_retains_uncertain_target_dispatch_across_retry() {
    let (db, writer, collector) = stores().await;
    let binding = binding();
    let uncertain = writer.reserve_target(&binding.config_sha256).await.unwrap();
    let confirmed = writer.reserve_target(&binding.config_sha256).await.unwrap();
    writer.release(&confirmed).await.unwrap();
    assert!(!collector.close_for_retirement(&binding).await.unwrap());
    writer.release(&uncertain).await.unwrap();
    assert!(collector.close_for_retirement(&binding).await.unwrap());
    assert!(writer.reserve_target(&binding.config_sha256).await.is_err());
    db.drop().await.unwrap();
}

fn dispatch_audit_request(sequence: i64) -> NativePoolAuditRequest {
    NativePoolAuditRequest {
        sequence,
        audit_id: uuid::Uuid::new_v4().to_string(),
        method: "POST".into(),
        path: "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims".into(),
        name: "fixture-claim".into(),
        request_digest: "a".repeat(64),
        receiver_uid: None,
        receiver_version: None,
        marker: None,
    }
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_audit_pending_send_holds_across_writer_fencing() {
    let (db, writer, collector) = stores().await;
    let binding = binding();
    let legacy = writer.reserve(&allocation(&binding)).await.unwrap();
    let writer =
        writer.with_audit_recording(Some("system:serviceaccount:fixture:cma".into()), false);
    assert!(writer
        .append_dispatch_audit(&legacy, "writer", &dispatch_audit_request(1))
        .await
        .is_err());
    assert!(writer
        .rows
        .find_one(doc! {"_id": &legacy})
        .await
        .unwrap()
        .unwrap()
        .get("dispatch_audit")
        .is_none());
    writer.release(&legacy).await.unwrap();

    let no_write = writer.reserve(&allocation(&binding)).await.unwrap();
    writer.selected(&no_write, &binding).await.unwrap();
    writer
        .claimed(&allocation(&binding), &binding, None)
        .await
        .unwrap();
    let permit = writer.reserve(&allocation(&binding)).await.unwrap();
    let original = "original-writer";
    let successor = "successor-writer";
    let first = dispatch_audit_request(1);
    writer
        .append_dispatch_audit(&permit, original, &first)
        .await
        .unwrap();
    assert!(writer
        .append_dispatch_audit(&permit, successor, &first)
        .await
        .is_err());
    assert!(writer.release(&permit).await.is_err());
    assert!(writer.selected(&permit, &binding).await.is_err());
    assert!(writer
        .seal_dispatch_audit(&permit, original, 1)
        .await
        .is_err());

    // Reassignment does not revoke a send that was already authorized.
    let changed = writer
        .rows
        .update_one(
            doc! {"_id":&permit, "dispatch_audit.writer":original},
            doc! {"$set":{"dispatch_audit.writer":successor}},
        )
        .await
        .unwrap();
    assert_eq!(changed.matched_count, 1);
    assert!(writer
        .seal_dispatch_audit(&permit, successor, 1)
        .await
        .is_err());
    assert!(writer
        .finish_dispatch_send(&permit, successor, &first.audit_id, 1)
        .await
        .is_err());
    assert!(writer
        .finish_dispatch_send(&permit, original, "other-audit-id", 1)
        .await
        .is_err());
    assert!(writer
        .finish_dispatch_send(&permit, original, &first.audit_id, 2)
        .await
        .is_err());
    assert!(!collector.close_for_retirement(&binding).await.unwrap());

    writer
        .finish_dispatch_send(&permit, original, &first.audit_id, 1)
        .await
        .unwrap();
    let second = dispatch_audit_request(2);
    assert!(writer
        .append_dispatch_audit(&permit, original, &second)
        .await
        .is_err());
    writer
        .append_dispatch_audit(&permit, successor, &second)
        .await
        .unwrap();
    writer
        .finish_dispatch_send(&permit, successor, &second.audit_id, 2)
        .await
        .unwrap();
    assert!(writer.release(&permit).await.is_err());
    writer
        .seal_dispatch_audit(&permit, successor, 2)
        .await
        .unwrap();
    assert!(writer
        .append_dispatch_audit(&permit, successor, &dispatch_audit_request(3))
        .await
        .is_err());
    let row = writer
        .rows
        .find_one(doc! {"_id": &permit})
        .await
        .unwrap()
        .unwrap();
    let audit = row.get_document("dispatch_audit").unwrap();
    assert_eq!(
        audit.get_str("principal").unwrap(),
        "system:serviceaccount:fixture:cma"
    );
    assert_eq!(audit.get_i64("sequence").unwrap(), 2);
    assert_eq!(audit.get_array("requests").unwrap().len(), 2);
    assert!(audit.get_bool("sealed").unwrap());
    assert!(!audit.contains_key("pending"));
    assert!(!collector.close_for_retirement(&binding).await.unwrap());
    writer.release(&permit).await.unwrap();
    assert!(collector.close_for_retirement(&binding).await.unwrap());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn native_pool_admission_retains_marked_uncertain_dispatch_after_sealing() {
    use layer3_adapter::agent_sandbox::NativePoolDispatchMarker;

    let (db, writer, collector) = stores().await;
    let binding = binding();
    let writer =
        writer.with_audit_recording(Some("system:serviceaccount:fixture:cma".into()), true);
    let permit = writer.reserve_target(&binding.config_sha256).await.unwrap();
    let mut request = dispatch_audit_request(1);
    assert!(writer
        .append_dispatch_audit(&permit, "writer", &request)
        .await
        .is_err());
    let id = uuid::Uuid::new_v4().to_string();
    request.method = "PATCH".into();
    request.path = format!(
        "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/ns/sandboxwarmpools/{}",
        binding.name
    );
    request.name = binding.name.clone();
    request.receiver_uid = Some(binding.uid.clone());
    request.receiver_version = Some("71".into());
    request.marker = Some(NativePoolDispatchMarker {
        id: id.clone(),
        checkpoint: "71".into(),
        patch_identity: Some(kube::api::ObjectMeta {
            name: Some(binding.name.clone()),
            namespace: Some("ns".into()),
            labels: Some([("cma/control-plane".into(), "deployment".into())].into()),
            ..Default::default()
        }),
        patch_spec: Some(serde_json::json!({
            "replicas":0, "sandboxTemplateRef":{"name":binding.template_name},
            "updateStrategy":{"type":"OnReplenish"},
        })),
    });
    writer
        .append_dispatch_audit(&permit, "writer", &request)
        .await
        .unwrap();
    writer
        .finish_dispatch_send(&permit, "writer", &request.audit_id, 1)
        .await
        .unwrap();
    writer
        .seal_dispatch_audit(&permit, "writer", 1)
        .await
        .unwrap();

    let row = writer
        .rows
        .find_one(doc! {"_id": &permit})
        .await
        .unwrap()
        .unwrap();
    let journal = row.get_document("dispatch_audit").unwrap();
    let entry = journal.get_array("requests").unwrap()[0]
        .as_document()
        .unwrap();
    let marker = entry.get_document("marker").unwrap();
    assert_eq!(marker.get_str("id").unwrap(), id);
    assert_eq!(marker.get_str("checkpoint").unwrap(), "71");
    let expected = marker.get_document("patch_identity").unwrap();
    assert_eq!(expected.get_str("name").unwrap(), binding.name);
    assert_eq!(expected.get_str("namespace").unwrap(), "ns");
    assert_eq!(
        expected
            .get_document("labels")
            .unwrap()
            .get_str("cma/control-plane")
            .unwrap(),
        "deployment"
    );
    let spec = marker.get_document("patch_spec").unwrap();
    assert_eq!(
        spec.get_document("sandboxTemplateRef")
            .unwrap()
            .get_str("name")
            .unwrap(),
        binding.template_name
    );
    assert_eq!(
        spec.get_document("updateStrategy")
            .unwrap()
            .get_str("type")
            .unwrap(),
        "OnReplenish"
    );
    assert_eq!(row.get_str("state").unwrap(), "dispatched");
    assert!(!collector.close_for_retirement(&binding).await.unwrap());
    db.drop().await.unwrap();
}
