//! Runtime ownership is independent of the retired CMA archive capability.
use super::*;
use cma_sandbox_adapter::hosted_provider_address_policy::provider_creator_allowed;
use cma_sandbox_adapter::hosted_provider_binding_state::{
    binding_identity_matches, native_binding_digest_allowed,
};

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
    pub fn for_retained_provider(client: SandboxClient) -> crate::Result<Self> {
        RuntimeEndpoint::parse(client.base_url(), "runtime.invalid")?;
        Self::with_discovery(RuntimeDiscovery::Provider(Arc::new(client)), None)
    }

    pub fn for_retained_opensandbox(client: SandboxClient) -> crate::Result<Self> {
        Self::for_retained_provider(client)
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
        let state = Arc::new(Mutex::new(TransportState::default()));
        let native_sessions = Arc::new(native_pool::session::PhysicalSessionGate::new(
            runtime_capacity.config(),
        ));
        native_sessions.register_pool(&state);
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
            state,
            subscriptions: None,
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: false,
            shared_runtime_output: false,
            native_close_agent_lane: false,
            open_reply_loss: None,
            native_transport: NativeRuntimeTransport::Direct,
            stale_turn_image: None,
            runtime_capacity,
            native_sessions,
            bounded_permission_state: false,
            bounded_update_relay: false,
            #[cfg(any(test, feature = "test-support"))]
            attachment_identity_lookups: Arc::default(),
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
        binding_identity_matches(&bound.sandbox_id, sandbox_id).then_some(claim.as_ref())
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
        if !native_binding_digest_allowed(digest.as_bytes()) {
            return Err(AdapterError::Rejected(
                "native runtime request digest is invalid".into(),
            ));
        }
        self.publish_native_identity(handle, sandbox_id, digest, &mut || Ok(()))
            .await
    }

    pub(super) async fn publish_native_identity(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: &str,
        publish: &mut (dyn FnMut() -> crate::Result<()> + Send),
    ) -> crate::Result<()> {
        if !native_binding_digest_allowed(digest.as_bytes()) {
            return Err(AdapterError::Rejected(
                "native runtime request digest is invalid".into(),
            ));
        }
        self.bind_identity(handle, sandbox_id, Some(digest), publish)
            .await
    }

    pub(super) async fn bind_sandbox(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
    ) -> crate::Result<()> {
        self.bind_identity(handle, sandbox_id, None, &mut || Ok(()))
            .await
    }

    async fn bind_identity(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: Option<&str>,
        publish: &mut (dyn FnMut() -> crate::Result<()> + Send),
    ) -> crate::Result<()> {
        if !provider_creator_allowed(sandbox_id) {
            return Err(AdapterError::Rejected(
                "runtime sandbox identity is invalid".into(),
            ));
        }
        let mut evicted = Vec::new();
        let mut state = self.state.lock().await;
        if let Some(existing) = state.bindings.get(handle) {
            if !binding_identity_matches(&existing.sandbox_id, sandbox_id) {
                return Err(AdapterError::Rejected(
                    "runtime handle is already bound to another sandbox".into(),
                ));
            }
            publish()?;
        } else {
            let store = self
                .archive_factory
                .as_ref()
                .map(|factory| factory.for_sandbox(sandbox_id))
                .transpose()?;
            #[cfg(not(test))]
            drop(store);
            publish()?;
            state.bindings.insert(
                handle.clone(),
                BoundRuntime {
                    sandbox_id: sandbox_id.into(),
                    request_sha256: None,
                    #[cfg(test)]
                    store,
                    #[cfg(not(test))]
                    store: (),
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
                native_transport::ephemeral::cancel_runtime(
                    &mut state,
                    &self.native_sessions,
                    handle,
                );
                evicted = state.evict_receiver_leases(handle);
            }
        }
        drop(state);
        drop(evicted);
        Ok(())
    }

    pub(super) async fn retire_runtime(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        let (links, evicted_leases) = {
            let mut state = self.state.lock().await;
            let epoch = state.runtime_epochs.entry(handle.clone()).or_default();
            *epoch = epoch.wrapping_add(1);
            state.bindings.remove(handle);
            state
                .attachment_receipts
                .retain(|(runtime, _), _| runtime != handle);
            state
                .attachment_order
                .retain(|(runtime, _), _| runtime != handle);
            native_transport::ephemeral::cancel_runtime(&mut state, &self.native_sessions, handle);
            state
                .slot_epochs
                .retain(|(runtime, _), _| runtime != handle);
            let evicted_leases = state.evict_receiver_leases(handle);
            let keys: Vec<_> = state
                .links
                .keys()
                .filter(|(runtime, _)| runtime == handle)
                .cloned()
                .collect();
            let links = keys
                .into_iter()
                .filter_map(|key| state.links.remove(&key))
                .collect::<Vec<_>>();
            (links, evicted_leases)
        };
        drop(evicted_leases);
        futures_util::future::join_all(links.into_iter().map(|link| link.stop())).await;
        Ok(())
    }
}

#[cfg(test)]
pub(super) use cma_sandbox_adapter::hosted_attachment_order_policy::ATTACHMENT_OPERATION_HISTORY;

impl TransportState {
    pub(super) fn invalidate_attachment(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        order: Option<(u64, u64)>,
        operation: &AttachmentOperation,
        fence: u64,
    ) -> Option<ActiveLink> {
        if let Some(order) = order {
            let needs_proof = self.needs_attachment_proof(key, operation.domain);
            let entry = self.attachment_order.get_mut(key).expect("issued order");
            if entry.accepted == Some(order) {
                if entry.renew(operation.domain, fence) {
                    self.advance_slot_epoch(key);
                }
            } else if entry.advance(operation, order, fence) {
                if needs_proof {
                    // A terminal receipt can be replayed on a different manager.
                    // Only the receiver can retire an independently owned live slot.
                    return None;
                }
                entry.select(operation.domain);
                self.attachment_receipts.remove(key);
                if let Some(link) = self.links.get(key) {
                    if entry.invalidated_link != Some(link.id) {
                        entry.clear_invalidated_link();
                        entry.invalidated_link = Some(link.id);
                    }
                    entry
                        .issued
                        .get_mut(operation)
                        .expect("reserved invalidation order")
                        .invalidates_link = true;
                }
                // A foreign candidate in flight still has its own pin and receiver proof.
                // Removing this receipt withdraws opens pinned to this exact incumbent.
                if self.links.contains_key(key) || entry.pending(operation.domain.other()).is_none()
                {
                    self.advance_slot_epoch(key);
                }
                return self.take_covered_invalidated_link(key, operation, fence);
            }
        }
        // A replay may finish closing only the link this operation captured.
        self.take_covered_invalidated_link(key, operation, fence)
    }

    pub(super) fn take_covered_invalidated_link(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        operation: &AttachmentOperation,
        fence: u64,
    ) -> Option<ActiveLink> {
        let entry = self.attachment_order.get_mut(key)?;
        let target = entry.invalidated_link?;
        let issued = entry.issued.get(operation)?;
        if !issued.invalidates_link && entry.accepted != Some((operation.origin, issued.sequence)) {
            return None;
        }
        let link = self.links.get(key).filter(|link| link.id == target);
        if link.is_some_and(|link| {
            link.authority.is_none_or(|authority| {
                authority.receipt_domain != Some(operation.domain) || authority.fence > fence
            })
        }) {
            return None;
        }
        entry.clear_invalidated_link();
        link?;
        self.links.remove(key)
    }
}

#[cfg(test)]
pub(super) struct AttachmentClosePause {
    pub(super) link_id: u64,
    pub(super) reached: tokio::sync::Notify,
    pub(super) resume: tokio::sync::Notify,
}

#[cfg(test)]
tokio::task_local! {
    pub(super) static ATTACHMENT_CLOSE_PAUSE: Arc<AttachmentClosePause>;
}

pub(super) async fn stop_invalidated_links(links: Vec<ActiveLink>) {
    let tasks: Vec<_> = links
        .into_iter()
        .map(|link| {
            #[cfg(test)]
            let pause = ATTACHMENT_CLOSE_PAUSE.try_with(Arc::clone).ok();
            tokio::spawn(async move {
                #[cfg(test)]
                if let Some(pause) = pause.filter(|pause| pause.link_id == link.id) {
                    pause.reached.notify_one();
                    pause.resume.notified().await;
                }
                link.stop().await;
            })
        })
        .collect();
    for task in tasks {
        let _ = task.await;
    }
}
