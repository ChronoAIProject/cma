//! Runtime ownership is independent of the retired CMA archive capability.
use super::*;

impl ProviderHostedControlTransport {
    /// Construct a provider transport with an explicit archive store binding.
    pub fn new(
        client: SandboxClient,
        archive_factory: Arc<dyn CheckpointArchiveStoreFactory>,
    ) -> crate::Result<Self> {
        RuntimeEndpoint::parse(client.base_url(), "runtime.invalid")?;
        Self::with_discovery(
            RuntimeDiscovery::Provider(Arc::new(client)),
            Some(archive_factory),
        )
    }

    /// Address retained provider runtimes through contract-4 control.
    pub fn for_retained_opensandbox(client: SandboxClient) -> crate::Result<Self> {
        RuntimeEndpoint::parse(client.base_url(), "runtime.invalid")?;
        Self::with_discovery(RuntimeDiscovery::Provider(Arc::new(client)), None)
    }

    pub fn for_agent_sandbox(
        client: crate::agent_sandbox::AgentSandboxClient,
    ) -> crate::Result<Self> {
        Self::for_agent_sandbox_with_transport(client, NativeRuntimeTransport::Direct)
    }

    pub fn for_agent_sandbox_with_transport(
        client: crate::agent_sandbox::AgentSandboxClient,
        mode: NativeRuntimeTransport,
    ) -> crate::Result<Self> {
        let mut transport =
            Self::with_discovery(RuntimeDiscovery::AgentSandbox(Arc::new(client)), None)?;
        transport.native_transport = mode;
        Ok(transport)
    }

    fn with_discovery(
        client: RuntimeDiscovery,
        archive_factory: Option<Arc<dyn CheckpointArchiveStoreFactory>>,
    ) -> crate::Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_DEADLINE)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|error| {
                AdapterError::Unavailable(format!(
                    "runtime HTTP client could not be built: {error}"
                ))
            })?;
        let runtime_capacity = match &client {
            RuntimeDiscovery::AgentSandbox(client) => client.runtime_capacity(),
            RuntimeDiscovery::Provider(_) => {
                RuntimeCapacityAuthority::new(Default::default()).map_err(AdapterError::Rejected)?
            }
        };
        Ok(Self {
            desktop_http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(3))
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .build()
                .map_err(|_| {
                    AdapterError::Unavailable("desktop control client could not be built".into())
                })?,
            owner_router: None,
            output_json_budget: false,
            client,
            http,
            archive_factory,
            state: Arc::new(Mutex::new(TransportState::default())),
            subscriptions: None,
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: false,
            shared_runtime_output: false,
            native_close_agent_lane: false,
            open_reply_loss: None,
            native_transport: NativeRuntimeTransport::Direct,
            stale_turn_image: None,
            #[cfg(test)]
            native_http_budget: runtime_capacity.requests.clone(),
            runtime_capacity,
            bounded_permission_state: false,
            bounded_update_relay: false,
        })
    }

    pub fn with_open_reply_loss(
        mut self,
        sandbox_id: String,
        claim: Arc<dyn crate::hosted::HostedOpenReplyLoss>,
    ) -> Self {
        self.open_reply_loss = Some((sandbox_id, claim));
        self
    }

    pub(super) async fn open_reply_loss_for(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<&dyn crate::hosted::HostedOpenReplyLoss> {
        let (sandbox_id, claim) = self.open_reply_loss.as_ref()?;
        let bound = self.binding(handle).await.ok()?;
        (bound.sandbox_id == *sandbox_id).then_some(claim.as_ref())
    }

    pub(super) async fn binding(&self, handle: &RuntimeHandle) -> crate::Result<BoundRuntime> {
        self.state
            .lock()
            .await
            .bindings
            .get(handle)
            .cloned()
            .ok_or_else(|| AdapterError::Unavailable("runtime has no sandbox binding".into()))
    }

    #[cfg(test)]
    pub(super) async fn archive(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<Arc<dyn CheckpointArchiveStore>> {
        if self.archive_factory.is_none() {
            return Err(AdapterError::Unsupported(
                "CMA archives are retired for this runtime transport".into(),
            ));
        }
        self.binding(handle).await?.store.ok_or_else(|| {
            AdapterError::Unavailable("runtime has no sandbox-bound checkpoint store".into())
        })
    }

    pub(super) async fn bind_native_identity(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: &str,
    ) -> crate::Result<()> {
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(AdapterError::Rejected(
                "native runtime request digest is invalid".into(),
            ));
        }
        self.bind_identity(handle, sandbox_id, Some(digest)).await
    }

    pub(super) async fn bind_sandbox(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
    ) -> crate::Result<()> {
        self.bind_identity(handle, sandbox_id, None).await
    }

    async fn bind_identity(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: Option<&str>,
    ) -> crate::Result<()> {
        if sandbox_id.is_empty()
            || sandbox_id.len() > 256
            || sandbox_id.trim() != sandbox_id
            || sandbox_id.chars().any(char::is_control)
        {
            return Err(AdapterError::Rejected(
                "runtime sandbox identity is invalid".into(),
            ));
        }
        let mut state = self.state.lock().await;
        if let Some(existing) = state.bindings.get(handle) {
            if existing.sandbox_id != sandbox_id {
                return Err(AdapterError::Rejected(
                    "runtime handle is already bound to another sandbox".into(),
                ));
            }
        } else {
            let store = self
                .archive_factory
                .as_ref()
                .map(|factory| factory.for_sandbox(sandbox_id))
                .transpose()?;
            #[cfg(not(test))]
            drop(store);
            state.bindings.insert(
                handle.clone(),
                BoundRuntime {
                    sandbox_id: sandbox_id.into(),
                    request_sha256: None,
                    #[cfg(test)]
                    store,
                },
            );
        }
        if let Some(digest) = digest {
            let binding = state
                .bindings
                .get_mut(handle)
                .expect("binding exists under the same lock");
            if binding.request_sha256.as_deref() != Some(digest) {
                binding.request_sha256 = Some(digest.into());
                let epoch = state.runtime_epochs.entry(handle.clone()).or_default();
                *epoch = epoch.wrapping_add(1);
                state.native_http.retain(|(runtime, _), slot| {
                    if runtime == handle {
                        slot.cancel();
                        false
                    } else {
                        true
                    }
                });
            }
        }
        Ok(())
    }
}
