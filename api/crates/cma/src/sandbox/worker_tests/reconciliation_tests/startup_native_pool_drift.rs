use super::*;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture as MongoFixture, LeaseTiming};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::*;
use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
use layer3_adapter::agent_sandbox::NativePoolBinding;
use layer3_adapter::runtime_bootstrap::{RUNTIME_BOOTSTRAP_LABEL, RUNTIME_HOME_LAYOUT_LABEL};
use mongodb::bson::doc;

struct MongoOrderStore {
    inner: Arc<MongoSandboxStore>,
    control: Arc<Control>,
    native: SandboxId,
}

#[async_trait::async_trait]
impl SandboxStore for MongoOrderStore {
    async fn create_sandbox(&self, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        self.inner.create_sandbox(sandbox).await
    }
    async fn get_sandbox(&self, id: &SandboxId) -> Result<Option<Sandbox>, SandboxStoreError> {
        if *id == self.native && self.control.cleanup.load(Ordering::SeqCst) == 0 {
            self.control.record("DURABLE_READ", id.as_str());
            self.control.fenced.notify_one();
        }
        self.inner.get_sandbox(id).await
    }
    async fn save_sandbox(&self, revision: u64, sandbox: Sandbox) -> Result<(), SandboxStoreError> {
        if sandbox.id == self.native {
            self.control.record("DURABLE_CAS", sandbox.id.as_str());
            self.control.fenced.notify_one();
        }
        self.inner.save_sandbox(revision, sandbox).await
    }
    async fn list_sandboxes(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.list_sandboxes(owner, page).await
    }
}

#[async_trait::async_trait]
impl SandboxReconciliationStore for MongoOrderStore {
    async fn sandbox_runtime_authority(
        &self,
        page: &PageRequest,
    ) -> Result<Page<Sandbox>, SandboxStoreError> {
        self.inner.sandbox_runtime_authority(page).await
    }
    async fn recover_runtime_loss(
        &self,
        _: SandboxRuntimeLossRequest,
    ) -> Result<SandboxRuntimeLossOutcome, SandboxStoreError> {
        panic!("startup fixture must retain every bound runtime")
    }
    async fn unowned_runtime_authority(
        &self,
        id: &SandboxId,
        generation: u64,
        runtime_id: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.control.assert_siblings_settled();
        self.control.cleanup.fetch_add(1, Ordering::SeqCst);
        self.control.record("ORPHAN_PHASE", id.as_str());
        self.inner
            .unowned_runtime_authority(id, generation, runtime_id)
            .await
    }
}

#[async_trait::async_trait]
impl SandboxMaintenanceStore for MongoOrderStore {
    async fn sandbox_maintenance_candidates(
        &self,
        _: &PageRequest,
    ) -> Result<Page<SandboxId>, SandboxStoreError> {
        assert!(self.control.background_sweep.load(Ordering::SeqCst));
        Ok(Page {
            items: Vec::new(),
            next: None,
        })
    }
    async fn schedule_inactivity_pause(
        &self,
        _: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        panic!("startup must not pause a runtime")
    }
    async fn preview_inactivity_pause(
        &self,
        _: SandboxInactivityPauseRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        panic!("startup must not preview maintenance")
    }
    async fn set_sandbox_always_on(
        &self,
        _: SandboxId,
        _: u64,
        _: bool,
    ) -> Result<Sandbox, SandboxStoreError> {
        panic!("startup must not change owner policy")
    }
    async fn schedule_image_rotation(
        &self,
        _: SandboxImageRotationRequest,
    ) -> Result<SandboxMaintenanceOutcome, SandboxStoreError> {
        panic!("startup must not rotate a runtime")
    }
}

fn native_config() -> AgentSandboxConfig {
    AgentSandboxConfig {
        namespace: "cma-test".into(),
        deployment: "test".into(),
        runtime_class: None,
        service_account: "cma-runtime".into(),
        image_pull_secrets: Vec::new(),
        template_network_policy: None,
        template_fs_group_change_policy: Some(NativeFsGroupChangePolicy::OnRootMismatch),
        native_claim_guard_enabled: false,
        native_resume_placement_enabled: false,
        runtime_startup_breaker_enabled: false,
        control_key: "fixture".repeat(8),
    }
}

async fn advance_clock(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
}

struct MongoNativeStartup {
    mongo: MongoFixture,
    native: fixture::NativeFixture,
    reconciler: SandboxReconciler,
    store: Arc<MongoOrderStore>,
    control: Arc<Control>,
    original: Sandbox,
    now: SystemTime,
}

impl MongoNativeStartup {
    async fn on_root_mismatch() -> Self {
        let policy = Some(NativeFsGroupChangePolicy::OnRootMismatch);
        let mongo = MongoFixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        let _ = mongo
            .rows
            .delete_one(doc! { "_id": mongo.ctx.resource_id() })
            .await
            .unwrap();
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let mut active = harness.create().await;
        let now = SystemTime::now();
        let stamp = rfc3339_at(now);
        let material = harness.credentials.issue(&active, 1, now).await.unwrap();
        active.status = SandboxStatus::Active;
        active.credential.key_generation = 1;
        active.credential.delivered = true;
        active.credential.current = Some(material.authority);
        active.runtime = Some(RuntimeBinding {
            runtime_id: "pending".into(),
            runtime_version: runtime_image(),
            provision_generation: Some(1),
            boot_id: Some("a".repeat(32)),
            bound_at: stamp.clone(),
        });
        active.lifecycle.runtime_generation_high_water = 1;
        active.lifecycle.home = Some(Box::new(
            SandboxHome::reserve(&active.id, home_tests::home_policy()).unwrap(),
        ));
        active.hydrate_operation_lease(None);
        active.work = SandboxWorkState::settled(stamp.clone());
        active.updated_at = stamp.clone();
        active.last_activity_at = stamp;
        let native = fixture::NativeFixture::with_fs_group_policy(&mut active, policy).await;
        active.revision = 1;
        active.validate().unwrap();
        let control = Control::new(native.api.state.clone(), false);
        let store = Arc::new(MongoOrderStore {
            inner: Arc::new(mongo.store.clone()),
            control: control.clone(),
            native: active.id.clone(),
        });
        store.inner.create_sandbox(active.clone()).await.unwrap();
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = active.runtime.as_ref().unwrap().runtime_version.clone();
        config.deployment.image.labels.extend([
            (RUNTIME_BOOTSTRAP_LABEL.into(), "1".into()),
            (RUNTIME_HOME_LAYOUT_LABEL.into(), "2".into()),
        ]);
        let other = InMemoryHostedBackend::default();
        let provisioning = CodexAdapter::with_backend(other.clone(), config.clone());
        for index in 0..8 {
            let mut sibling = active.clone();
            sibling.id = SandboxId(format!("sbx_zz_startup_{index}"));
            assert!(
                active.id < sibling.id,
                "native must occupy the first admission wave"
            );
            sibling.name = format!("startup-sibling-{index}");
            sibling.lifecycle.home = None;
            sibling.runtime.as_mut().unwrap().boot_id = None;
            let spec = crate::sandbox::runtime_mapping::sandbox_spec(&sibling, "test").unwrap();
            let req = layer3_adapter::RuntimeProvisionRequest::new(1, spec);
            let handle = provisioning.provision_runtime(&req).await.unwrap();
            sibling.runtime.as_mut().unwrap().runtime_id = handle.0;
            sibling.validate().unwrap();
            store.inner.create_sandbox(sibling).await.unwrap();
        }
        let cfg = native_config();
        let client =
            AgentSandboxClient::new(native.api.client.clone(), cfg.clone(), "fixture").unwrap();
        let homes =
            Arc::new(NativeHomeVolumes::new(native.api.client.clone(), cfg, "fixture").unwrap());
        let backend = backend::Backend {
            native: AgentSandboxBackend::new(client, Arc::new(backend::Transport(control.clone()))),
            other,
            control: control.clone(),
        };
        let adapter = Arc::new(
            CodexAdapter::with_backend(backend, config).with_home_volumes(Arc::new(
                backend::Homes {
                    inner: homes,
                    control: control.clone(),
                },
            )),
        );
        let inventory = adapter.runtime_inventory().await.unwrap();
        let page = PageRequest {
            limit: 100,
            cursor: None,
        };
        let authority = store.inner.sandbox_runtime_authority(&page).await.unwrap();
        assert_eq!((inventory.len(), authority.items.len()), (9, 9));
        let reconciler = SandboxReconciler::new(
            store.clone(),
            adapter,
            Arc::new(harness.policy.clone()),
            "test".into(),
        );
        assert_eq!(reconciler.binding_concurrency(authority.items.iter()), 8);
        {
            let mut api = native.api.state.lock().unwrap();
            api.calls.clear();
            api.assignments.clear();
            api.assignment_boundaries.clear();
        }
        let fixture = Self {
            mongo,
            native,
            reconciler,
            store,
            control,
            original: active,
            now,
        };
        fixture.assert_original_stored().await;
        fixture
    }

    fn pool_binding(&self) -> &NativePoolBinding {
        let home = self.original.lifecycle.home.as_ref().unwrap();
        &home.native_pool.as_ref().unwrap().request.pool
    }

    fn is_held(&self) -> bool {
        self.reconciler.binding_is_held(&self.original.id)
    }

    fn assert_assignments(&self, expected: usize) {
        assert_eq!(
            self.native.api.state.lock().unwrap().assignments.len(),
            expected
        );
    }

    async fn initialize_startup(&self) -> Result<(), SandboxStoreError> {
        let init = self.reconciler.initialize(self.now);
        tokio::time::timeout(Duration::from_secs(10), init)
            .await
            .unwrap()
    }

    async fn assert_original_stored(&self) {
        let stored = self
            .store
            .inner
            .get_sandbox(&self.original.id)
            .await
            .unwrap();
        assert_eq!(stored, Some(self.original.clone()));
    }

    fn assert_held_resources_untouched(&self, api: &api::ApiState) {
        assert!(api.assignments.is_empty());
        assert!(!api
            .calls
            .iter()
            .any(|(kind, id)| kind == "ORPHAN_PHASE" && id == self.original.id.as_str()));
        assert!(!api.calls.iter().any(|(method, resource)| {
            method == "DELETE"
                && [self.native.claim_path.as_str(), api::MEMBER, api::VOLUME]
                    .contains(&resource.as_str())
        }));
    }

    async fn start_background_sweep(&self) {
        self.control.background_sweep.store(true, Ordering::SeqCst);
        // An earlier inspection can already have backed off these historical
        // bindings. Drive a fresh binding page once every sibling is due.
        advance_clock(300).await;
        self.reconciler.settle_fixture_bindings().await.unwrap();
        assert!(self.is_held());
        assert!(self.control.other_settled.load(Ordering::SeqCst) >= 16);
    }

    async fn close(self) {
        self.mongo.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_native_pool_drift_holds_original_binding_and_recovers_after_repair() {
    let fixture = MongoNativeStartup::on_root_mismatch().await;
    let path = format!(
        "{}/sandboxtemplates/{}",
        api::PREFIX,
        fixture.pool_binding().template_name
    );
    let (original, original_member) = {
        let mut api = fixture.native.api.state.lock().unwrap();
        let template = api.rows.get_mut(&path).unwrap();
        let original = template.clone();
        template["spec"]["podTemplate"]["spec"]["securityContext"]["fsGroupChangePolicy"] =
            json!("Always");
        // Both failures protect the member from publication and cleanup.
        let member = api.rows.get_mut(api::MEMBER).unwrap();
        let original_member = member.clone();
        member["metadata"]["ownerReferences"][0]["uid"] = json!("different-claim");
        (original, original_member)
    };
    fixture.control.other_gate.add_permits(64);
    fixture.control.status_gate.add_permits(16);
    fixture.reconciler.settle_fixture_bindings().await.unwrap();
    assert!(fixture.is_held());
    fixture.control.assert_no_cleanup();
    fixture.assert_assignments(0);
    {
        let mut api = fixture.native.api.state.lock().unwrap();
        api.rows.insert(api::MEMBER.into(), original_member);
    }
    // A new manager sees the original durable binding with spec drift alone.
    advance_clock(60).await;
    fixture.control.other_settled.store(0, Ordering::SeqCst);
    fixture.initialize_startup().await.unwrap();
    assert_eq!(fixture.control.other_settled.load(Ordering::SeqCst), 8);
    fixture
        .control
        .assert_retained_cleanup(&fixture.original.id);
    assert!(fixture.is_held());
    fixture.assert_original_stored().await;
    fixture.assert_assignments(0);

    fixture.start_background_sweep().await;
    {
        let mut api = fixture.native.api.state.lock().unwrap();
        fixture.assert_held_resources_untouched(&api);
        api.rows.insert(path, original);
    }
    advance_clock(60).await;
    for _ in 0..8 {
        fixture.reconciler.run_due(fixture.now).await.unwrap();
        if !fixture.is_held() {
            break;
        }
        advance_clock(60).await;
    }
    assert!(!fixture.is_held());
    fixture.assert_original_stored().await;
    fixture.assert_assignments(1);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_native_pool_drift_or_absence_preserves_retained_binding() {
    for (pool_absent, template_absent) in [(true, false), (false, true), (true, true)] {
        let fixture = MongoNativeStartup::on_root_mismatch().await;
        let binding = fixture.pool_binding().clone();
        let pool = format!("{}/sandboxwarmpools/{}", api::PREFIX, binding.name);
        let template = format!("{}/sandboxtemplates/{}", api::PREFIX, binding.template_name);
        let hidden = {
            let mut state = fixture.native.api.state.lock().unwrap();
            let mut hidden = Vec::new();
            for (absent, path) in [(pool_absent, pool), (template_absent, template)] {
                if absent {
                    hidden.push((path.clone(), state.rows.remove(&path).unwrap()));
                }
            }
            hidden
        };
        if template_absent && !pool_absent {
            let provider = AgentSandboxClient::new(
                fixture.native.api.client.clone(),
                native_config(),
                "fixture",
            )
            .unwrap();
            let pools = provider.warm_pools();
            let mut spec = binding.spec.clone();
            spec.cpu_millis += 100;
            let healthy = pools.configure(&spec, 2).await.unwrap();
            {
                let mut state = fixture.native.api.state.lock().unwrap();
                let path = format!("{}/sandboxwarmpools/{}", api::PREFIX, healthy.binding.name);
                let row = state.rows.get_mut(&path).unwrap();
                row["status"] = json!({
                    "observedGeneration": row["metadata"]["generation"],
                    "readyReplicas": 2
                });
            }
            let listed = pools.inventory().await.unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].binding, healthy.binding);
        }
        fixture.control.other_gate.add_permits(64);
        fixture.control.status_gate.add_permits(16);
        fixture.initialize_startup().await.unwrap();
        assert_eq!(fixture.control.other_settled.load(Ordering::SeqCst), 8);
        fixture.assert_original_stored().await;
        if !template_absent {
            // An intact original template authorizes the retained binding
            // after pool removal. Startup can then check orphan authority.
            assert!(!fixture.is_held());
            {
                let state = fixture.native.api.state.lock().unwrap();
                assert_eq!(state.assignments.len(), 1);
                for resource in [fixture.native.claim_path.as_str(), api::MEMBER, api::VOLUME] {
                    assert!(state.rows.contains_key(resource));
                    assert!(!state
                        .calls
                        .iter()
                        .any(|(method, path)| method == "DELETE" && path == resource));
                }
            }
            fixture.close().await;
            continue;
        }
        fixture
            .control
            .assert_retained_cleanup(&fixture.original.id);
        assert!(fixture.is_held());

        fixture.start_background_sweep().await;
        {
            let mut state = fixture.native.api.state.lock().unwrap();
            fixture.assert_held_resources_untouched(&state);
            // Model a replacement seen under the original name. It cannot
            // discharge a hold, even if all its other fields match.
            for (path, object) in &hidden {
                let mut replacement = object.clone();
                replacement["metadata"]["uid"] = json!("replacement");
                state.rows.insert(path.clone(), replacement);
            }
        }
        advance_clock(60).await;
        let refusal = fixture
            .reconciler
            .settle_fixture_bindings()
            .await
            .unwrap_err();
        assert!(matches!(refusal, SandboxStoreError::Unavailable(ref reason)
            if reason.ends_with("native pool binding UID changed")));
        assert!(fixture.is_held());
        // Restore provider visibility of the original objects, not recreation.
        {
            let mut state = fixture.native.api.state.lock().unwrap();
            assert!(state.assignments.is_empty());
            for (path, object) in hidden {
                state.rows.insert(path, object);
            }
        }
        for _ in 0..8 {
            advance_clock(300).await;
            fixture.reconciler.run_due(fixture.now).await.unwrap();
            if !fixture.is_held() {
                break;
            }
        }
        assert!(!fixture.is_held());
        fixture.assert_original_stored().await;
        fixture.assert_assignments(1);
        fixture.close().await;
    }
}
