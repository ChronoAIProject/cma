use super::*;
use layer3_adapter::wire::v4::BootstrapRuntimeReceipt;
use layer3_adapter::AdapterError;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hold {
    Request,
    Reply,
}

pub(super) struct Suspension {
    original_fence: u64,
    hold: Hold,
    entered: Notify,
    resume: Notify,
    stale_fence: Mutex<Option<u64>>,
    committed: Mutex<Option<BootstrapRuntimeReceipt>>,
}

impl Suspension {
    async fn suspend(&self) {
        self.entered.notify_one();
        self.resume.notified().await;
    }

    pub(super) async fn exchange(
        &self,
        backend: &InMemoryHostedBackend,
        handle: &RuntimeHandle,
        request: &HostedMutation,
        fence: u64,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        if fence != self.original_fence {
            return backend.exchange_mutation(handle, request).await;
        }
        if self.hold == Hold::Request {
            self.suspend().await;
        }
        let reply = backend.exchange_mutation(handle, request).await;
        if let Err(AdapterError::StaleFence { current_fence }) = &reply {
            *self.stale_fence.lock().unwrap() = Some(*current_fence);
        }
        if self.hold == Hold::Reply {
            let Ok(HostedMutationReceipt::Bootstrap(receipt)) = &reply else {
                panic!("the original Bootstrap must have physically committed");
            };
            *self.committed.lock().unwrap() = Some(receipt.receipt.clone());
            self.suspend().await;
        }
        reply
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_takeover_releases_the_old_request_after_successor_execution() {
    Box::pin(exercise_takeover(Hold::Request)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_takeover_releases_the_committed_reply_to_its_old_worker() {
    Box::pin(exercise_takeover(Hold::Reply)).await;
}

async fn exercise_takeover(hold: Hold) {
    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let harness = Harness::new(vec!["true".into()], 0, Duration::ZERO).await;
    let credentials = RoutedCredentialProvider::new(custody.clone()).await;
    let credentials = Some(credentials.controller.as_ref());
    let at = layer2_core::now_rfc3339();
    let original = admit(&store, harness.create().await, &at).await;
    let attachment = stage_home(&store, &original).await;
    let barrier = Arc::new(Suspension {
        hold,
        original_fence: original.lease.op_fence,
        entered: Notify::new(),
        resume: Notify::new(),
        stale_fence: Mutex::default(),
        committed: Mutex::default(),
    });
    let adapter = Arc::new(
        CodexAdapter::with_backend(
            SlowBootstrap {
                inner: harness.backend.clone(),
                delay: Delay::Takeover(barrier.clone()),
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(Arc::new(InstallationHome(attachment))),
    );
    let worker = harness.worker_with_runtime_image(
        &original.lease.owner_member,
        adapter.clone(),
        NATIVE_POOL_FIXTURE_IMAGE,
    );
    let replacement =
        harness.worker_with_runtime_image("replacement", adapter, NATIVE_POOL_FIXTURE_IMAGE);
    harness.backend.record_credential_requests();
    let mut first =
        worker.execute_cold_create_in_fixture_scope(&store, credentials, &custody, &original);
    tokio::select! {
        _ = &mut first => panic!("first worker ended before the Bootstrap barrier"),
        signal = tokio::time::timeout(Duration::from_secs(15), barrier.entered.notified()) => {
            signal.expect("first worker did not dispatch Bootstrap");
        }
    }

    let phases = store.sandbox_phases("provisioning");
    assert!(phases
        .release_displaced_operation_lease(&original)
        .await
        .unwrap());
    let incumbent = store
        .read_admitted_sandbox_operation(
            &original.sandbox_id,
            layer2_core::sandbox_shard_id(original.sandbox_id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(next) = phases
        .claim_expired_operation(&incumbent, "replacement", original.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("replacement did not take the displaced lease");
    };
    assert_eq!(next.owner_epoch, original.owner_epoch + 1);
    assert_eq!(next.lease.op_fence, original.lease.op_fence + 1);
    assert_eq!(
        next.lease.originating_fence(),
        original.lease.originating_fence()
    );
    assert!(!phases
        .release_displaced_operation_lease(&original)
        .await
        .unwrap());

    // Without reachable receiver authority, even a committed but undelivered
    // result cannot settle the new owner's Mongo rows.
    let before = store.sandbox_events(&next.sandbox_id, 0, 20).await.unwrap();
    let calls = harness.backend.bootstrap_requests().len();
    let unreachable = with_receiver_during_bootstrap(
        &store,
        &next,
        Some(Arc::new(AtomicBool::new(true))),
        Box::pin(replacement.execute_cold_create(&store, credentials, &custody, &next)),
    )
    .await;
    assert!(matches!(unreachable, Err(PhaseBError::CustodyLost)));
    assert_eq!(harness.backend.bootstrap_requests().len(), calls);
    assert_eq!(
        store
            .get_sandbox(&next.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Provisioning
    );
    assert_eq!(
        store.sandbox_events(&next.sandbox_id, 0, 20).await.unwrap(),
        before
    );
    assert_eq!(
        database
            .collection::<Document>("workspaces")
            .count_documents(doc! {"sandbox_id": next.sandbox_id.as_str(), "status": "ready"})
            .await
            .unwrap(),
        0
    );

    let success = replacement
        .execute_cold_create_in_fixture_scope(&store, credentials, &custody, &next)
        .await
        .unwrap();
    let owner = harness.backend.bootstrap_sandbox_owners().pop().unwrap();
    assert_eq!(
        (owner.instance_id.as_str(), owner.epoch),
        ("replacement", next.owner_epoch)
    );
    assert_eq!(success.bootstrap.authority_fence, next.lease.op_fence);
    assert_eq!(
        success.bootstrap.receipt.rt_op_id,
        original
            .keys()
            .supervisor_operation_key("bootstrap")
            .as_str()
    );
    let workspace = harness
        .backend
        .bootstrap_requests()
        .last()
        .unwrap()
        .1
        .request
        .default_workspace
        .workspace_id
        .clone();

    // Resume the original future after the old receiver timer would have fired.
    // Its packet or real ACK must reach the original caller and Mongo CAS.
    tokio::time::sleep(Duration::from_millis(1400)).await;
    barrier.resume.notify_one();
    let late = first.await;
    match hold {
        Hold::Request => {
            assert_eq!(
                *barrier.stale_fence.lock().unwrap(),
                Some(next.lease.op_fence),
                "the runtime refused the actual late packet at the successor fence"
            );
            assert!(late.is_err());
        }
        Hold::Reply => {
            let first_receipt =
                late.expect("the original worker receives its physical Bootstrap ACK");
            assert_eq!(first_receipt.bootstrap.receipt, success.bootstrap.receipt);
            assert_eq!(
                barrier.committed.lock().unwrap().as_ref(),
                Some(&success.bootstrap.receipt)
            );
            assert!(matches!(
                store
                    .commit_cold_create(&original, &custody, first_receipt, &at)
                    .await
                    .unwrap(),
                Confirmed::StaleFence | Confirmed::Superseded
            ));
        }
    }
    let requests = harness.backend.bootstrap_requests();
    assert_eq!(
        requests.len(),
        2,
        "one original packet and one successor packet"
    );
    assert_eq!(requests[0].0, requests[1].0);
    assert_eq!(requests[0].1.request, requests[1].1.request);
    assert_eq!(requests[0].1.provenance, requests[1].1.provenance);
    assert_eq!(
        store.sandbox_events(&next.sandbox_id, 0, 20).await.unwrap(),
        before
    );
    assert_eq!(
        store
            .commit_cold_create(&next, &custody, success, &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let events = store.sandbox_events(&next.sandbox_id, 0, 20).await.unwrap();
    crate::sandbox::worker_tests::base_creation::assert_cold_workspace_publication_order(
        &events, &workspace,
    );
    database.drop().await.unwrap();
}
