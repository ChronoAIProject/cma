use super::super::super::create_receiver::with_receiver_during_bootstrap;
use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;

#[path = "bootstrap_takeover.rs"]
mod takeover;

enum Delay {
    Reply(Arc<AtomicBool>),
    Takeover(Arc<takeover::Suspension>),
}

struct SlowBootstrap {
    inner: InMemoryHostedBackend,
    delay: Delay,
}

#[async_trait::async_trait]
impl HostedBackend for SlowBootstrap {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }
    async fn observe_runtime(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.observe_runtime(handle).await
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.inner.inventory().await
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.inner.exchange(handle, request).await
    }
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        let HostedMutation::Bootstrap(envelope) = request else {
            return self.inner.exchange_mutation(handle, request).await;
        };
        match &self.delay {
            Delay::Reply(held) => {
                let reply = self.inner.exchange_mutation(handle, request).await?;
                held.store(true, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(1400)).await;
                held.store(false, Ordering::SeqCst);
                Ok(reply)
            }
            Delay::Takeover(suspension) => {
                suspension
                    .exchange(&self.inner, handle, request, envelope.authority_fence)
                    .await
            }
        }
    }
    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn slow_bootstrap_reply_publishes_the_first_committed_effect_once() {
    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let harness = Harness::new(vec![], 0, Duration::ZERO).await;
    let credentials = RoutedCredentialProvider::new(custody.clone()).await;
    let at = layer2_core::now_rfc3339();
    let ctx = admit(&store, harness.create().await, &at).await;
    let attachment = stage_home(&store, &ctx).await;
    let held = Arc::new(AtomicBool::new(false));
    let runtime = Arc::new(
        CodexAdapter::with_backend(
            SlowBootstrap {
                inner: harness.backend.clone(),
                delay: Delay::Reply(held.clone()),
            },
            CodexSandboxSpec::default(),
        )
        .with_home_volumes(Arc::new(InstallationHome(attachment))),
    );
    let worker = harness.worker_with_runtime_image(
        &ctx.lease.owner_member,
        runtime,
        NATIVE_POOL_FIXTURE_IMAGE,
    );
    harness.backend.record_credential_requests();
    let result = with_receiver_during_bootstrap(
        &store,
        &ctx,
        Some(held),
        Box::pin(worker.execute_cold_create(
            &store,
            Some(credentials.controller.as_ref()),
            &custody,
            &ctx,
        )),
    )
    .await;
    let receipt =
        result.expect("the original worker must consume the slow committed Bootstrap reply");
    let requests = harness.backend.bootstrap_requests();
    assert_eq!(requests.len(), 1, "one physical Bootstrap dispatch");
    assert_eq!(
        receipt.bootstrap.receipt.rt_op_id,
        requests[0].1.request.rt_op_id
    );
    assert_eq!(
        store
            .commit_cold_create(&ctx, &custody, receipt, &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let events = store.sandbox_events(&ctx.sandbox_id, 0, 20).await.unwrap();
    crate::sandbox::worker_tests::base_creation::assert_cold_workspace_publication_order(
        &events,
        &requests[0].1.request.default_workspace.workspace_id,
    );
    assert_eq!(
        store
            .get_sandbox(&ctx.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Active
    );
    database.drop().await.unwrap();
}

async fn stage_home(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> layer3_adapter::HomeVolumeAttachment {
    store.begin_cold_create_allocation(ctx).await.unwrap();
    let mut parent = store.read_executing_create(ctx).await.unwrap().unwrap();
    let home = fixture_home(&ctx.sandbox_id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let revision = parent.revision;
    parent.revision += 1;
    store
        .save_cold_create_progress(ctx, revision, &parent)
        .await
        .unwrap();
    attachment
}
