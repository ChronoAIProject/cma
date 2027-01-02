use super::*;

impl FencedNativeFixture {
    pub(in crate::sandbox::worker_tests) fn worker_with_default_home_policy(
        &self,
        image: &str,
        adapter: Arc<dyn SandboxAdapter>,
    ) -> Arc<SandboxWorker> {
        self.worker_with_adapter(
            image,
            "fixture-member",
            adapter,
            self.provider.home_policy(),
        )
    }

    pub(in crate::sandbox::worker_tests) fn worker_with_adapter(
        &self,
        image: &str,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter>,
        home_policy: layer3_adapter::HomeVolumePolicy,
    ) -> Arc<SandboxWorker> {
        self.worker_with_grant(
            image,
            holder,
            adapter,
            home_policy,
            MongoOperationGrant {
                store: self.store.clone(),
                routing: DispatchRouting::fixture(),
            },
            self.custody.clone(),
            false,
        )
    }

    pub(in crate::sandbox::worker_tests) fn worker_for_routing(
        &self,
        image: &str,
        holder: &str,
        store: Arc<MongoSandboxStore>,
        custody: Arc<MongoSandboxCredentialStore>,
        routing: DispatchRouting,
    ) -> Arc<SandboxWorker> {
        self.worker_with_grant(
            image,
            holder,
            self.adapter(image),
            self.provider.home_policy(),
            MongoOperationGrant { store, routing },
            custody,
            false,
        )
    }

    pub(in crate::sandbox::worker_tests) fn prepared_create_worker(
        &self,
        image: &str,
        holder: &str,
        engine_enabled: bool,
    ) -> Arc<SandboxWorker> {
        self.worker_with_grant(
            image,
            holder,
            self.adapter(image),
            self.provider.home_policy(),
            MongoOperationGrant {
                store: self.store.clone(),
                routing: DispatchRouting::fixture_for(holder),
            },
            self.custody.clone(),
            engine_enabled,
        )
    }

    fn worker_with_grant(
        &self,
        image: &str,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter>,
        home_policy: layer3_adapter::HomeVolumePolicy,
        grant: MongoOperationGrant,
        custody: Arc<MongoSandboxCredentialStore>,
        prepared_create_engine_enabled: bool,
    ) -> Arc<SandboxWorker> {
        let store = grant.store.clone();
        let harness = &self.provider.harness;
        let managed = self
            .managed
            .as_ref()
            .map(|provider| provider.controller.clone());
        let credentials: Arc<dyn SandboxCredentialController> = match &managed {
            Some(controller) => controller.clone(),
            None => harness.credentials.clone(),
        };
        let mut config = SandboxWorkerConfig::new(holder, "test", image, harness.policy.clone())
            .with_home_policy(Some(home_policy))
            .with_prepared_create_engine(prepared_create_engine_enabled);
        config.retry_delay = self.provider.retry_delay;
        let worker = SandboxWorker::new_with_funding(
            harness.worker_dependencies(store.clone(), adapter.clone(), credentials.clone()),
            config,
            self.funding.clone(),
        );
        let receiver = DurableSandboxReceiverCustody::new(
            Arc::new(grant),
            Arc::new(Receiver::new(adapter.clone(), store.clone())),
        );
        worker
            .install_scoped_operations(
                store.clone(),
                receiver,
                RetainedSandboxEffects {
                    worker: Arc::downgrade(&worker),
                    store: store.clone(),
                    managed_credentials: managed,
                    credential_store: custody.clone(),
                    image_update: NativeImageUpdate::new(
                        store.clone(),
                        adapter,
                        self.funding.clone(),
                        credentials,
                        custody,
                        "test".into(),
                    ),
                },
            )
            .unwrap();
        worker
    }
}
