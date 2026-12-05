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
        if mode != NativeRuntimeTransport::Direct {
            native_transport::caller_witness::initialize();
        }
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

    pub(super) async fn read_native_boot_before_publication(
        &self,
        handle: &RuntimeHandle,
        expected: &crate::agent_sandbox::PodBinding,
        digest: &str,
        request: &crate::RuntimeStatusRequest,
        boot_id: &str,
    ) -> crate::Result<()> {
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Err(AdapterError::Unsupported(
                "retained runtime boot proof is unavailable".into(),
            ));
        };
        if self.native_transport == NativeRuntimeTransport::Direct {
            if client.pod_binding(handle).await? != *expected {
                return Err(AdapterError::Rejected(
                    "retained runtime receiver changed before boot proof".into(),
                ));
            }
            let address = std::net::SocketAddr::new(expected.pod_ip, SUPERVISOR_PORT);
            let endpoint =
                RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                    .with_control_token(client.control_token(&expected.sandbox_name))
                    .with_direct_receiver(handle, expected);
            let frame = RequestFrame::RuntimeStatus(request.clone());
            let ResponseFrame::RuntimeStatus(status) =
                self.control_exchange(&endpoint, &frame).await?
            else {
                return Err(AdapterError::Rejected(
                    "retained runtime status was not returned".into(),
                ));
            };
            status.validate_for(request)?;
            if status.boot_id != boot_id || client.pod_binding(handle).await? != *expected {
                return Err(AdapterError::Rejected(
                    "retained runtime boot or Pod changed".into(),
                ));
            }
            return Ok(());
        }
        // This isolated control exchange never changes the serving transport or its pools.
        let probe =
            Self::for_agent_sandbox_with_transport(client.as_ref().clone(), self.native_transport)?;
        probe
            .bind_native_identity(handle, &request.sandbox_id, digest)
            .await?;
        let endpoint = probe.endpoint(handle).await?;
        if endpoint
            .native_binding()
            .is_none_or(|(_, current)| current != expected)
        {
            return Err(AdapterError::Rejected(
                "retained runtime receiver changed before boot proof".into(),
            ));
        }
        let body = serde_json::to_vec(&RequestFrame::RuntimeStatus(request.clone()))
            .map_err(|_| AdapterError::Rejected("runtime status request is invalid".into()))?;
        let reply = probe
            .native_http(
                &endpoint,
                http::Method::POST,
                endpoint.control()?,
                body,
                8192,
            )
            .await?;
        if !reply.status.is_success() {
            return Err(AdapterError::Unavailable(
                "retained runtime status was refused".into(),
            ));
        }
        let ResponseFrame::RuntimeStatus(status) = serde_json::from_slice(&reply.bytes)
            .map_err(|_| AdapterError::Rejected("retained runtime status is invalid".into()))?
        else {
            return Err(AdapterError::Rejected(
                "retained runtime status was not returned".into(),
            ));
        };
        status.validate_for(request)?;
        if status.boot_id != boot_id || client.pod_binding(handle).await? != *expected {
            return Err(AdapterError::Rejected(
                "retained runtime boot or Pod changed".into(),
            ));
        }
        Ok(())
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
        self.publish_native_identity(handle, sandbox_id, digest, &mut || {})
            .await
    }

    pub(super) async fn publish_native_identity(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: &str,
        publish: &mut (dyn FnMut() + Send),
    ) -> crate::Result<()> {
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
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
        self.bind_identity(handle, sandbox_id, None, &mut || {})
            .await
    }

    async fn bind_identity(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: Option<&str>,
        publish: &mut (dyn FnMut() + Send),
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
        // Both caches are inaccessible to their readers until the caller's
        // hosted-state guard and this transport guard have both been released.
        publish();
        Ok(())
    }
}

pub(super) const ATTACHMENT_OPERATION_HISTORY: usize = 128;

impl AttachmentOrder {
    pub(super) fn can_issue(&self, key: &(u64, String, String)) -> bool {
        let origin = key.0;
        self.accepted.is_some_and(|accepted| origin < accepted.0)
            || self.issued.contains_key(key)
            || (self
                .forgotten_through
                .is_none_or(|evicted| origin > evicted)
                && (self.issued.len() < ATTACHMENT_OPERATION_HISTORY
                    || self.eviction_candidate(origin).is_some()))
    }

    fn eviction_candidate(&self, origin: u64) -> Option<&(u64, String, String)> {
        self.issued
            .iter()
            .filter(|(key, issued)| {
                key.0 < origin
                    && self.accepted != Some((key.0, issued.sequence))
                    && issued.active.strong_count() == 0
                    && !issued.invalidates_link
            })
            .min_by_key(|(key, issued)| (key.0, issued.sequence))
            .map(|(key, _)| key)
    }

    pub(super) fn issue(
        &mut self,
        key: (u64, String, String),
        sequence: u64,
    ) -> Option<(u64, Arc<()>)> {
        let origin = key.0;
        if self.accepted.is_some_and(|accepted| origin < accepted.0) {
            // The accepted origin already orders this historical operation.
            return None;
        }
        if let Some(issued) = self.issued.get_mut(&key) {
            issued.retried = true;
            let active = issued.active.upgrade().unwrap_or_else(|| Arc::new(()));
            issued.active = Arc::downgrade(&active);
            return Some((issued.sequence, active));
        }
        if self.issued.len() == ATTACHMENT_OPERATION_HISTORY {
            let oldest = self
                .eviction_candidate(origin)
                .expect("admitted history has room");
            let oldest = oldest.clone();
            self.forgotten_through = Some(
                self.forgotten_through
                    .map_or(oldest.0, |previous| previous.max(oldest.0)),
            );
            self.issued.remove(&oldest);
        }
        let active = Arc::new(());
        self.issued.insert(
            key,
            IssuedAttachmentOrder {
                sequence,
                retried: false,
                active: Arc::downgrade(&active),
                invalidates_link: false,
            },
        );
        Some((sequence, active))
    }

    pub(super) fn clear_invalidated_link(&mut self) {
        if self.invalidated_link.take().is_some() {
            self.issued.retain(|(origin, _, _), issued| {
                issued.invalidates_link = false;
                self.accepted.is_none_or(|accepted| *origin >= accepted.0)
            });
        }
    }
}

impl TransportState {
    pub(super) fn accept_attachment_order(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        order: (u64, u64),
        fence: u64,
    ) -> bool {
        let entry = self.attachment_order.entry(key.clone()).or_default();
        if entry.accepted.is_some_and(|accepted| accepted >= order) || fence < entry.accepted_fence
        {
            return false;
        }
        entry.accepted = Some(order);
        entry.accepted_fence = fence;
        entry
            .issued
            .retain(|(origin, _, _), issued| *origin >= order.0 || issued.invalidates_link);
        true
    }

    pub(super) fn invalidate_attachment(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        order: Option<(u64, u64)>,
        operation: &(u64, String, String),
        fence: u64,
    ) -> Option<ActiveLink> {
        let current = if let Some(order) = order {
            let entry = self.attachment_order.get_mut(key).expect("issued order");
            if entry.accepted == Some(order) {
                if fence > entry.accepted_fence {
                    entry.accepted_fence = fence;
                    self.advance_slot_epoch(key);
                }
                true
            } else if self.accept_attachment_order(key, order, fence) {
                self.attachment_receipts.remove(key);
                self.advance_slot_epoch(key);
                true
            } else {
                false
            }
        } else {
            false
        };
        if let Some(entry) = self.attachment_order.get_mut(key) {
            if current {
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
            }
        }
        self.take_covered_invalidated_link(key, fence, (!current).then_some(operation))
    }

    pub(super) fn take_covered_invalidated_link(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        fence: u64,
        operation: Option<&(u64, String, String)>,
    ) -> Option<ActiveLink> {
        let entry = self.attachment_order.get_mut(key)?;
        let target = entry.invalidated_link?;
        if operation.is_some_and(|operation| {
            !entry
                .issued
                .get(operation)
                .is_some_and(|issued| issued.invalidates_link)
        }) {
            return None;
        }
        let link = self.links.get(key).filter(|link| link.id == target);
        if link.is_some_and(|link| {
            link.authority_fence
                .is_some_and(|authority| authority > fence)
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
