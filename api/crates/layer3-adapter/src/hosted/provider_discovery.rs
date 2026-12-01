use super::*;
use crate::hosted::HostedMutationReceipt;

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

    pub(super) async fn endpoint(&self, handle: &RuntimeHandle) -> crate::Result<RuntimeEndpoint> {
        match &self.client {
            RuntimeDiscovery::Provider(client) => {
                let advertised = client.endpoint(handle.as_str(), SUPERVISOR_PORT).await?;
                RuntimeEndpoint::parse(client.base_url(), &advertised.endpoint)
            }
            RuntimeDiscovery::AgentSandbox(client) => {
                let (identity, cached) = self.native_endpoint_state(handle).await;
                let hint = match self.native_transport {
                    NativeRuntimeTransport::Direct => None,
                    // Initial status is pinned to the acknowledged incarnation.
                    // HTTP checkout proves any change from the cached slot.
                    _ => crate::agent_sandbox::relay_readiness_retry::acknowledged_pod(handle)
                        .or(cached),
                };
                let binding = match hint {
                    Some(binding) => binding,
                    None => client.pod_binding(handle).await?,
                };
                let address = std::net::SocketAddr::new(binding.pod_ip, SUPERVISOR_PORT);
                let endpoint =
                    RuntimeEndpoint::parse("http://runtime.invalid", &format!("http://{address}"))?
                        .with_control_token(client.control_token(&binding.sandbox_name));
                Ok(if self.native_transport != NativeRuntimeTransport::Direct {
                    endpoint
                        .with_native_binding(handle.clone(), binding)
                        .with_native_identity(identity)
                } else {
                    endpoint.with_direct_receiver(handle, &binding)
                })
            }
        }
    }

    pub(super) fn auth_header<'a>(
        &'a self,
        endpoint: &'a RuntimeEndpoint,
    ) -> (&'static str, &'a str) {
        match &self.client {
            RuntimeDiscovery::Provider(client) => client.auth_header(),
            RuntimeDiscovery::AgentSandbox(_) => (
                "x-cma-runtime-token",
                endpoint.control_token().unwrap_or_default(),
            ),
        }
    }
    pub(super) async fn remember_attachment_receipts(
        &self,
        handle: &RuntimeHandle,
        provenance: &crate::wire::v4::MutationProvenance,
        runtime_epoch: Option<u64>,
        receipt: &HostedMutationReceipt,
    ) {
        use crate::wire::v4::AgentReopenOutcome;

        let mut state = self.state.lock().await;
        if state.runtime_epochs.get(handle).copied() != runtime_epoch {
            // Retirement between dispatch and receipt consumption supersedes
            // this process-local attachment record.
            return;
        }
        if let HostedMutationReceipt::PurgeSlot(reply) = receipt {
            let key = (handle.clone(), reply.receipt.slot.clone());
            if state
                .attachment_receipts
                .get(&key)
                .is_some_and(|entry| entry.originating_fence < provenance.originating_fence)
            {
                state.attachment_receipts.remove(&key);
            }
            return;
        }
        let mut record = |slot: &AgentSlot,
                          conversation: &crate::ConversationId,
                          rt_op_id: &str,
                          fence,
                          confirmed_stream: Option<uuid::Uuid>| {
            let key = (handle.clone(), slot.clone());
            let origin = provenance.originating_fence;
            let previous = state.attachment_receipts.get(&key);
            if previous.is_some_and(|entry| entry.originating_fence > origin) {
                return;
            }
            let stream = if let Some(stream) = confirmed_stream {
                Arc::new(std::sync::OnceLock::from(stream))
            } else {
                previous
                    .filter(|entry| {
                        entry.identity.boot_id == provenance.runtime.boot_id
                            && entry.identity.rt_op_id == rt_op_id
                            && &entry.identity.conversation_id == conversation
                    })
                    .map_or_else(Default::default, |entry| Arc::clone(&entry.stream))
            };
            state.attachment_receipts.insert(
                key,
                super::AttachmentReceipt {
                    originating_fence: origin,
                    identity: crate::hosted::HostedAttachmentIdentity {
                        runtime: handle.clone(),
                        slot: slot.clone(),
                        authority_fence: fence,
                        boot_id: provenance.runtime.boot_id.clone(),
                        rt_op_id: rt_op_id.to_owned(),
                        conversation_id: conversation.clone(),
                        stream_id: None,
                    },
                    stream,
                },
            );
        };
        match receipt {
            HostedMutationReceipt::OpenComplete(reply) => record(
                &reply.receipt.resources.agent_id,
                &reply.receipt.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                None,
            ),
            HostedMutationReceipt::PrepareResources(reply) => record(
                &reply.receipt.resources.agent_id,
                &reply.receipt.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                Some(reply.receipt.output_stream_id),
            ),
            HostedMutationReceipt::Restart(reply) => record(
                &reply.receipt.reopened.agent_id,
                &reply.receipt.reopened.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                None,
            ),
            HostedMutationReceipt::RestoreAndReopen(reply) => {
                for outcome in &reply.receipt.agents {
                    if let AgentReopenOutcome::Reopened(agent) = outcome {
                        record(
                            &agent.agent_id,
                            &agent.conversation_id,
                            &reply.receipt.rt_op_id,
                            reply.authority_fence,
                            None,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) async fn attachment_identity(
        &self,
        key: &(RuntimeHandle, AgentSlot),
        authority_fence: u64,
        conversation_id: &str,
    ) -> crate::Result<(
        Option<crate::hosted::HostedAttachmentIdentity>,
        Option<Arc<std::sync::OnceLock<uuid::Uuid>>>,
    )> {
        use super::super::hosted_control_transport::current_attachment_identity;

        let supplied_identity = current_attachment_identity();
        let (cached_identity, pinned_stream) = self
            .state
            .lock()
            .await
            .attachment_receipts
            .get(key)
            .filter(|cached| {
                cached.identity.conversation_id.0.as_ref() == conversation_id
                    && supplied_identity.as_ref().is_none_or(|supplied| {
                        supplied.boot_id == cached.identity.boot_id
                            && supplied.rt_op_id == cached.identity.rt_op_id
                    })
            })
            .map(|cached| (Some(cached.identity.clone()), Some(cached.stream.clone())))
            .unwrap_or_default();
        let mut identity = supplied_identity.or(cached_identity);
        if let Some(identity) = &mut identity {
            if let Some(stream) = pinned_stream
                .as_ref()
                .and_then(|stream| stream.get().copied())
            {
                if identity
                    .stream_id
                    .is_some_and(|expected| expected != stream)
                {
                    return Err(AdapterError::Rejected(
                        "attachment changed the pinned output stream".into(),
                    ));
                }
                identity.stream_id = Some(stream);
            }
        }
        if let Some(identity) = &identity {
            if identity.runtime != key.0
                || identity.slot != key.1
                || identity.authority_fence == 0
                || identity.authority_fence > authority_fence
                || identity.conversation_id.0.as_ref() != conversation_id
                || identity.boot_id.len() != 32
                || !identity
                    .boot_id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
                || !super::super::reply::valid_sha256(&identity.rt_op_id)
                || identity.stream_id.is_some_and(|stream| stream.is_nil())
            {
                return Err(AdapterError::Rejected(
                    "attachment differs from the accepted runtime receipt".into(),
                ));
            }
        }
        Ok((identity, pinned_stream))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prepared_attachment_uses_the_receipts_confirmed_stream() {
        use crate::wire::v4::PrepareAgentResourcesReceipt;
        use crate::wire::FencedReceipt;

        let transport = ProviderHostedControlTransport::for_retained_opensandbox(
            SandboxClient::new("http://localhost", "fixture"),
        )
        .unwrap();
        let handle = RuntimeHandle::new("runtime-1");
        let (request, opened) = super::super::open::open_fixture();
        let mut provenance = request.provenance.unwrap();
        let prepared_fence = opened.authority_fence + 1;
        let key = (handle.clone(), opened.receipt.resources.agent_id.clone());
        let conversation = opened.receipt.conversation_id.clone();
        let stream = uuid::Uuid::from_u128(1);
        let rt_op_id = "f".repeat(64);
        let prepared = HostedMutationReceipt::PrepareResources(FencedReceipt::new(
            prepared_fence,
            PrepareAgentResourcesReceipt {
                rt_op_id: rt_op_id.clone(),
                resources: opened.receipt.resources,
                conversation_id: conversation.clone(),
                output_stream_id: stream,
            },
        ));
        provenance.originating_fence = prepared_fence;
        transport
            .remember_attachment_receipts(&handle, &provenance, None, &prepared)
            .await;
        let (identity, _) = transport
            .attachment_identity(&key, prepared_fence, conversation.0.as_ref())
            .await
            .unwrap();
        let identity = identity.unwrap();
        assert_eq!(identity.rt_op_id, rt_op_id);
        assert_eq!(identity.stream_id, Some(stream));
    }

    #[tokio::test]
    async fn replacement_open_gets_its_own_stream_pin() {
        let transport = ProviderHostedControlTransport::for_retained_opensandbox(
            SandboxClient::new("http://localhost", "fixture"),
        )
        .unwrap();
        let handle = RuntimeHandle::new("runtime-1");
        let (request, mut receipt) = super::super::open::open_fixture();
        let key = (handle.clone(), receipt.receipt.resources.agent_id.clone());
        let conversation = receipt.receipt.conversation_id.clone();
        let mut provenance = request.provenance.unwrap();
        let original_fence = provenance.originating_fence;
        for (fence, rt_op_id) in [
            (original_fence, receipt.receipt.rt_op_id.clone()),
            (original_fence + 1, "f".repeat(64)),
        ] {
            provenance.originating_fence = fence;
            receipt.authority_fence = fence;
            receipt.receipt.rt_op_id = rt_op_id;
            let open = crate::hosted::HostedMutationReceipt::OpenComplete(receipt.clone());
            transport
                .remember_attachment_receipts(&handle, &provenance, None, &open)
                .await;
            let (identity, stream) = transport
                .attachment_identity(&key, receipt.authority_fence, conversation.0.as_ref())
                .await
                .unwrap();
            assert_eq!(identity.unwrap().stream_id, None);
            let stream_id = uuid::Uuid::from_u128(1);
            stream.unwrap().set(stream_id).unwrap();
            transport
                .remember_attachment_receipts(&handle, &provenance, None, &open)
                .await;
            let (identity, _) = transport
                .attachment_identity(&key, receipt.authority_fence, conversation.0.as_ref())
                .await
                .unwrap();
            assert_eq!(identity.unwrap().stream_id, Some(stream_id));
        }
    }
}
