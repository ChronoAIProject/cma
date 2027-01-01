use super::*;

impl FencedNativeFixture {
    pub(in crate::sandbox::worker_tests) fn worker_with_default_home_policy(
        &self,
        image: &str,
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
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
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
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
        )
    }

    fn worker_with_grant(
        &self,
        image: &str,
        holder: &str,
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        home_policy: layer3_adapter::HomeVolumePolicy,
        grant: MongoOperationGrant,
        custody: Arc<MongoSandboxCredentialStore>,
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
            .with_home_policy(Some(home_policy));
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
