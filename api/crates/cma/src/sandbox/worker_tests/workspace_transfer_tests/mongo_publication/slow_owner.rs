use super::*;
use crate::agent_manager::{
    shard_router::DispatchRouting,
    takeover::{DurableSandboxReceiverCustody, MongoOperationGrant, SandboxEpochReceiver},
};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, SANDBOX_OWNER_CHALLENGE_TTL_MS,
};

#[derive(Default)]
pub(super) struct Checkout {
    pub(super) started: Notify,
    pub(super) complete: Notify,
    confirmed: Mutex<Vec<SandboxTransportOwner>>,
}

#[async_trait::async_trait]
impl SandboxEpochReceiver for Checkout {
    async fn challenge(
        &self,
        _: &RuntimeHandle,
        owner: &SandboxTransportOwner,
    ) -> Result<SandboxOwnerChallenge, SandboxStoreError> {
        Ok(SandboxOwnerChallenge {
            owner: owner.clone(),
            nonce: "workspace-challenge".into(),
            nonce_valid_for_ms: SANDBOX_OWNER_CHALLENGE_TTL_MS,
        })
    }
    async fn confirm(
        &self,
        _: &RuntimeHandle,
        confirmation: &SandboxOwnerConfirmation,
    ) -> Result<SandboxOwnerAcknowledgement, SandboxStoreError> {
        assert_eq!(confirmation.nonce, "workspace-challenge");
        self.confirmed
            .lock()
            .unwrap()
            .push(confirmation.owner.clone());
        Ok(SandboxOwnerAcknowledgement {
            owner: confirmation.owner.clone(),
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn slow_workspace_checkout_on_active_parent_keeps_epoch_and_publishes_once() {
    let harness = Harness::new(vec![], 0, Duration::ZERO).await;
    let (pools, mut parent, mut workspace, _, _) = owned(&harness, None).await;
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let db = client.database(&name);
    parent.revision = 1;
    parent.status = SandboxStatus::Active;
    parent.hydrate_operation_lease(None);
    store.create_sandbox(parent.clone()).await.unwrap();
    let rows = db.collection::<Document>("sandboxes");
    rows.update_one(
        doc! {"_id": parent.id.as_str()},
        doc! {"$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(parent.id.as_str()))}},
    )
    .await
    .unwrap();
    workspace.id = layer2_core::WorkspaceId("workspace-slow-checkout".into());
    workspace.name = "slow-checkout".into();
    workspace.path = "/home/cma/slow-checkout".into();
    let WorkspaceAdmissionResult::Created(workspace) = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace,
            kind: WorkspaceAdmissionKind::Manual,
            event_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap()
    else {
        panic!("expected the new manual Workspace");
    };
    let calls = Arc::new(Mutex::new(Vec::new()));
    let checkout = Arc::new(Checkout::default());
    let runtime = CodexAdapter::with_backend(
        RecordingBackend {
            backend: harness.backend.clone(),
            initializations: calls.clone(),
            initialization_gate: None,
            checkout: Some(checkout.clone()),
        },
        CodexSandboxSpec::default(),
    )
    .with_home_volumes(pools);
    let routing = DispatchRouting::fixture();
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(runtime),
        },
        WorkspaceWorkerConfig::new("fixture-member", "test").with_replicas(true),
    );
    worker
        .install_sandbox_receiver(
            Arc::new(DurableSandboxReceiverCustody::new(
                Arc::new(MongoOperationGrant {
                    store: store.clone(),
                    routing: routing.clone(),
                }),
                checkout.clone(),
            )),
            routing,
        )
        .unwrap();
    let mut pending = {
        let worker = worker.clone();
        let id = workspace.id.clone();
        tokio::spawn(async move { worker.run_one(&id, SystemTime::now()).await })
    };
    tokio::select! {
        result = &mut pending => panic!("initializer ended before checkout: {result:?}"),
        arrived = tokio::time::timeout(Duration::from_secs(12), checkout.started.notified()) => {
            arrived.expect("first InitializeWorkspace never reached the runtime");
            assert_eq!(calls.lock().unwrap().len(), 1, "one InitializeWorkspace reached the runtime");
        }
    }
    // In staging the AM scheduled its own retry after 30 seconds. A live
    // first worker must still own the same checkout at that point.
    tokio::select! {
        result = &mut pending => panic!("original worker abandoned the slow Workspace checkout: {result:?}"),
        () = tokio::time::sleep(Duration::from_secs(31)) => (),
    }
    let original = checkout.confirmed.lock().unwrap().first().unwrap().clone();
    let competing = worker.run_one(&workspace.id, SystemTime::now());
    assert!(!tokio::time::timeout(Duration::from_secs(3), competing)
        .await
        .expect("the competing tick must join existing work")
        .unwrap());
    assert_eq!(
        store.active_receiver_epoch(&parent.id).await.unwrap(),
        original.epoch
    );
    assert_eq!(checkout.confirmed.lock().unwrap().as_slice(), &[original]);
    checkout.complete.notify_one();
    assert!(pending.await.unwrap().unwrap());
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(
        store
            .get_workspace(&workspace.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Ready
    );
    let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    assert_eq!(events.iter().filter(|event| matches!(&event.kind, SandboxEventKind::WorkspaceReady { workspace_id, .. } if workspace_id == &workspace.id)).count(), 1);
    db.drop().await.unwrap();
}
