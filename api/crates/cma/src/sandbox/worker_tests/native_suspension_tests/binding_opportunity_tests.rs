//! Exercise the production scheduler with real retained-home adoption/status.
use super::*;
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::SandboxHome;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{
    AgentSlot, ConversationChannel, ConversationUpdate, HomeVolumeAttachment, HomeVolumeReceipt,
    HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, RuntimeObservation,
    RuntimeProvisionRequest,
};
use std::sync::mpsc;
use tokio::sync::Semaphore;

#[path = "binding_parent_race_tests.rs"]
mod parent_races;

type StatusHook = Arc<dyn Fn(bool) -> futures_util::future::BoxFuture<'static, ()> + Send + Sync>;

struct SlowBackend {
    inner: NativeBackend,
    adoption: Duration,
    status: Duration,
    clock: Arc<ProviderClock>,
    permits: Arc<Semaphore>,
    status_hook: Option<StatusHook>,
}

#[derive(Default)]
struct ProviderClock {
    inhibit: Mutex<Option<mpsc::Sender<()>>>,
}

impl ProviderClock {
    fn freeze(&self) {
        let (release, wait) = mpsc::channel::<()>();
        // Tokio inhibits automatic advancement while a blocking task is
        // outstanding. Mongo socket readiness can still wake the test.
        tokio::task::spawn_blocking(move || {
            let _ = wait.recv();
        });
        assert!(self.inhibit.lock().unwrap().replace(release).is_none());
    }

    async fn delay(&self, duration: Duration) {
        struct FreezeOnDrop<'a>(&'a ProviderClock);
        impl Drop for FreezeOnDrop<'_> {
            fn drop(&mut self) {
                self.0.freeze();
            }
        }

        let _freeze = FreezeOnDrop(self);
        drop(self.inhibit.lock().unwrap().take().unwrap());
        tokio::time::sleep(duration).await;
    }
}

struct RetainedHome(HomeVolumeAttachment);

#[async_trait::async_trait]
impl HomeVolumeStore for RetainedHome {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        self.0.request.scope.clone()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("adoption must never allocate a replacement Home");
    }

    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(home, &self.0);
        Ok(())
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("a retained runtime must protect its Home");
    }
}

async fn seed_binding(
    store: &MongoSandboxStore,
    now: SystemTime,
) -> (Sandbox, NativeBackend, Arc<RetainedHome>, CodexSandboxSpec) {
    let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
    let mut home = SandboxHome::reserve(&active.id, home_tests::home_policy()).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority("kubernetes-pvc-v1", &["fixture", "runtime", "test"])
            .unwrap(),
    );
    home.bind(HomeVolumeReceipt {
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "original-disk".into(),
        native_authority: None,
    })
    .unwrap();
    let homes = Arc::new(RetainedHome(home.attachment().unwrap()));
    active.lifecycle.home = Some(Box::new(home));
    active.updated_at = rfc3339_at(now);
    active.last_activity_at = active.updated_at.clone();
    let mut config = CodexSandboxSpec::default();
    config.deployment.image.uri = active.runtime.as_ref().unwrap().runtime_version.clone();
    let backend = NativeBackend::default();
    let adapter = CodexAdapter::with_backend(backend.clone(), config.clone())
        .with_home_volumes(homes.clone());
    let runtime = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(
            1,
            sandbox_spec(&active, "test").unwrap(),
        ))
        .await
        .unwrap();
    let mut status = adapter.runtime_status(&runtime).await.unwrap();
    let binding = active.runtime.as_mut().unwrap();
    binding.runtime_id = runtime.0;
    binding.boot_id = Some(status.boot_id.clone());
    // Capture the exact physical process identity. This status represents the
    // installed and credentialed runtime at the start of reconciliation.
    status.installation_ready = true;
    status.credential_ready = true;
    *backend.status_override.lock().unwrap() = Some(status);
    store.create_sandbox(active.clone()).await.unwrap();
    let active = store.get_sandbox(&active.id).await.unwrap().unwrap();
    (active, backend, homes, config)
}

async fn advance_retry_backoff() {
    tokio::time::advance(Duration::from_secs(30)).await;
}

fn assert_elapsed(started: tokio::time::Instant, seconds: u64) {
    assert_eq!(started.elapsed(), Duration::from_secs(seconds));
}

#[async_trait::async_trait]
impl HostedBackend for SlowBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.inner.inventory().await
    }
    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        let _permit = self.permits.clone().acquire_owned().await.unwrap();
        self.clock.delay(self.adoption).await;
        self.inner.adopt(handle, request).await
    }
    async fn reclaim(&self, observation: &RuntimeObservation) -> layer3_adapter::Result<()> {
        self.inner.reclaim(observation).await
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        let _permit = self.permits.clone().acquire_owned().await.unwrap();
        let status = matches!(request, RequestFrame::RuntimeStatus(_));
        if status {
            self.clock.delay(self.status).await;
            if let Some(hook) = &self.status_hook {
                hook(false).await;
            }
        }
        let response = self.inner.exchange(handle, request).await;
        if status && response.is_ok() {
            if let Some(hook) = &self.status_hook {
                hook(true).await;
            }
        }
        response
    }
    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation: &str,
        worktree: &str,
        settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
                worktree,
                settings,
                updates,
            )
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn due_reserved_composite_adoption_finishes_in_six_to_nineteen_seconds_with_unchanged_boot() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    for seconds in [6, 19, 21] {
        let clock = Arc::new(ProviderClock::default());
        clock.freeze();
        let (client, name, store) = database().await;
        let store = Arc::new(store);
        let now = SystemTime::now();
        let (active, provider, homes, config) = seed_binding(&store, now).await;
        let permits = Arc::new(Semaphore::new(1));
        let backend = SlowBackend {
            inner: provider.clone(),
            adoption: Duration::from_secs(seconds / 2),
            status: Duration::from_secs(seconds - seconds / 2),
            clock: clock.clone(),
            permits: permits.clone(),
            status_hook: None,
        };
        let adapter =
            Arc::new(CodexAdapter::with_backend(backend, config).with_home_volumes(homes));
        let reconciler = SandboxReconciler::new(
            store.clone(),
            adapter,
            Arc::new(harness.policy.clone()),
            "test".into(),
        );
        let started = tokio::time::Instant::now();
        assert!(reconciler.run_due(now).await.unwrap());
        assert_elapsed(started, 5);
        assert_eq!(permits.available_permits(), 1);
        assert_eq!(
            store.get_sandbox(&active.id).await.unwrap(),
            Some(active.clone())
        );
        assert!(reconciler.binding_is_held(&active.id));
        advance_retry_backoff().await;
        // Inventory/authority discovery uses the first slice. No slow call has
        // started or lost its opportunity when it yields at the binding cursor.
        let started = tokio::time::Instant::now();
        assert!(!reconciler.run_due(now).await.unwrap());
        assert_elapsed(started, 0);
        let started = tokio::time::Instant::now();
        assert!(!reconciler.run_due(now).await.unwrap());
        assert_elapsed(started, seconds.min(20));
        assert_eq!(permits.available_permits(), 1);
        assert_eq!(reconciler.binding_is_held(&active.id), seconds > 20);
        assert_eq!(
            store.get_sandbox(&active.id).await.unwrap(),
            Some(active.clone())
        );
        assert!(reconciler.run_due(now).await.unwrap());
        // Successful adoption resets the hint; another first attempt is still
        // bounded by five seconds. A >20s refusal remains held through backoff.
        let started = tokio::time::Instant::now();
        assert!(reconciler.run_due(now).await.unwrap());
        assert_elapsed(started, if seconds <= 20 { 5 } else { 0 });
        assert_eq!(permits.available_permits(), 1);
        assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
        assert_eq!(provider.calls.snapshot(), ["create"]);
        client.database(&name).drop().await.unwrap();
    }
}
