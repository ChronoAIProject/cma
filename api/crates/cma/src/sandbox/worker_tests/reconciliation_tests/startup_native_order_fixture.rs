struct NativeStartup<S = store::Store> {
    native: fixture::NativeFixture,
    reconciler: SandboxReconciler,
    store: Arc<S>,
    control: Arc<Control>,
    original: Sandbox,
    now: SystemTime,
}
impl NativeStartup {
    async fn with_fs_group_policy(
        record_boot: bool,
        refuse_status: bool,
        policy: Option<NativeFsGroupChangePolicy>,
    ) -> Self {
        Self::with_default_image(record_boot, refuse_status, policy, None).await
    }

    async fn with_default_image(
        record_boot: bool,
        refuse_status: bool,
        policy: Option<NativeFsGroupChangePolicy>,
        released_image: Option<String>,
    ) -> Self {
        let (original, active, now) = active_fixture().await;
        Self::prepare(
            (active, now, original.harness.policy),
            record_boot,
            refuse_status,
            policy,
            released_image,
            async |native, control| store::Store {
                inner: InMemorySandboxStore::default(),
                control,
                native,
            },
        )
        .await
    }
}

impl<S: SandboxStore + ReconciliationStore + 'static> NativeStartup<S> {
    async fn prepare(
        seed: (Sandbox, SystemTime, SandboxPolicy),
        record_boot: bool,
        refuse_status: bool,
        policy: Option<NativeFsGroupChangePolicy>,
        released_image: Option<String>,
        open_store: impl AsyncFnOnce(SandboxId, Arc<Control>) -> S,
    ) -> Self {
        let (mut active, now, sandbox_policy) = seed;
        // The provider setup future owns the Kubernetes request state. Keep it
        // off the default test thread stack while the Mongo setup is pending.
        let native = Box::pin(fixture::NativeFixture::with_fs_group_policy(
            &mut active,
            policy,
        ))
        .await;
        active.revision = 1;
        if record_boot {
            active.runtime.as_mut().unwrap().boot_id = None;
        }
        active.validate().unwrap();
        let control = Control::new(native.api.state.clone(), refuse_status);
        let store = Arc::new(open_store(active.id.clone(), control.clone()).await);
        store.create_sandbox(active.clone()).await.unwrap();
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = active.runtime.as_ref().unwrap().runtime_version.clone();
        config.deployment.image.labels.insert(
            layer3_adapter::runtime_bootstrap::RUNTIME_BOOTSTRAP_LABEL.into(),
            "1".into(),
        );
        config.deployment.image.labels.insert(
            layer3_adapter::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL.into(),
            "2".into(),
        );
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
            let handle = provisioning
                .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                    1,
                    crate::sandbox::runtime_mapping::sandbox_spec(&sibling, "test").unwrap(),
                ))
                .await
                .unwrap();
            sibling.runtime.as_mut().unwrap().runtime_id = handle.0;
            sibling.validate().unwrap();
            store.create_sandbox(sibling).await.unwrap();
        }
        let native_config = AgentSandboxConfig {
            namespace: "cma-test".into(),
            deployment: "test".into(),
            runtime_class: None,
            service_account: "cma-runtime".into(),
            image_pull_secrets: Vec::new(),
            template_network_policy: None,
            template_fs_group_change_policy: policy,
            native_claim_guard_enabled: false,
            native_resume_placement_enabled: false,
            runtime_startup_breaker_enabled: false,
            control_key: "fixture".repeat(8),
        };
        let client =
            AgentSandboxClient::new(native.api.client.clone(), native_config.clone(), "fixture")
                .unwrap();
        let homes = Arc::new(
            NativeHomeVolumes::new(native.api.client.clone(), native_config, "fixture").unwrap(),
        );
        if let Some(image) = &released_image {
            config.deployment.image.uri.clone_from(image);
        }
        let adapter = Arc::new(
            CodexAdapter::with_backend(
                backend::Backend {
                    native: AgentSandboxBackend::new(
                        client,
                        Arc::new(backend::Transport(control.clone())),
                    ),
                    other,
                    control: control.clone(),
                },
                config,
            )
            .with_home_volumes(Arc::new(backend::Homes {
                inner: homes,
                control: control.clone(),
            })),
        );
        let inventory = adapter.runtime_inventory().await.unwrap();
        let authority = store
            .sandbox_runtime_authority(&layer2_core::sandbox::store::PageRequest {
                limit: 100,
                cursor: None,
            })
            .await
            .unwrap();
        assert_eq!(inventory.len(), 9);
        assert_eq!(authority.items.len(), 9);
        let authority = authority
            .items
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        let reconciler = SandboxReconciler::new(
            store.clone(),
            adapter,
            Arc::new(sandbox_policy),
            "test".into(),
        );
        assert_eq!(
            reconciler.startup_binding_schedule(&authority, &inventory, true),
            (8, "none")
        );
        {
            let mut api = native.api.state.lock().unwrap();
            api.calls.clear();
            api.assignments.clear();
            api.assignment_boundaries.clear();
        }
        Self {
            native,
            reconciler,
            store,
            control,
            original: active,
            now,
        }
    }

    fn assert_native_order(&self, fence: &str) {
        let api = self.native.api.state.lock().unwrap();
        assert_eq!(
            api.assignments.len(),
            1,
            "fresh backend must acknowledge one native assignment"
        );
        let assigned = api.assignment_boundaries[0];
        let position = |event: &str| {
            api.calls
                .iter()
                .position(|(kind, _)| kind == event)
                .unwrap()
        };
        let bound = position("NATIVE_BIND");
        let status = position("STATUS_ENTER");
        let returned = position("STATUS_RETURN");
        let durable = position(fence);
        assert!(assigned <= bound && bound < status && status < returned && returned < durable);
        // These are real Kubernetes reads around assignment delivery and after
        // the held status reply, not a synthetic closure's phase labels.
        let pods = api::POD.rsplit_once('/').unwrap().0;
        for path in [&self.native.claim_path, api::MEMBER, pods, api::VOLUME] {
            for (start, end) in [(0, assigned), (assigned, bound), (returned + 1, durable)] {
                assert!(
                    api.calls[start..end]
                        .iter()
                        .any(|(method, found)| method == "GET" && found == path),
                    "missing native proof of {path} between {start} and {end}: {:?}",
                    api.calls
                );
            }
        }
    }
}

type FencedNativeStartup = NativeStartup<ObservedMongoStore>;

impl FencedNativeStartup {
    async fn open(record_boot: bool, refuse_status: bool, released_image: Option<String>) -> Self {
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let mut sandbox = harness.create().await;
        let now = SystemTime::now();
        let at = rfc3339_at(now);
        sandbox.status = SandboxStatus::Active;
        sandbox.work.settle(at.clone());
        sandbox.hydrate_operation_lease(None);
        sandbox.lifecycle.runtime_generation_high_water = 1;
        sandbox.lifecycle.home = Some(Box::new(
            SandboxHome::reserve(&sandbox.id, home_tests::home_policy()).unwrap(),
        ));
        // NativeFixture materializes this binding against its provider before insertion.
        sandbox.runtime = Some(RuntimeBinding {
            runtime_id: "fixture-native".into(),
            runtime_version: runtime_image(),
            provision_generation: Some(1),
            boot_id: None,
            bound_at: at,
        });
        Self::prepare(
            (sandbox, now, harness.policy),
            record_boot,
            refuse_status,
            None,
            released_image,
            ObservedMongoStore::open,
        )
        .await
    }

    async fn drop_database(&self) {
        self.store.database.drop().await.unwrap();
    }
}
