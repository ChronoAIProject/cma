use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};

pub(super) struct AttachmentMutation {
    epoch: Option<u64>,
    issued: BTreeMap<AgentSlot, (u64, u64)>,
}

impl TransportState {
    fn accept_attachment_order(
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
        entry.issued.retain(|(origin, _, _), _| *origin >= order.0);
        true
    }
}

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
    pub(super) async fn attachment_mutation(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
        provenance: &crate::wire::v4::MutationProvenance,
        operation: &str,
    ) -> AttachmentMutation {
        let slots: Vec<_> = match mutation {
            HostedMutation::OpenComplete(_)
            | HostedMutation::PrepareResources(_)
            | HostedMutation::Restart(_)
            | HostedMutation::PurgeSlot(_) => mutation.slot().into_iter().collect(),
            HostedMutation::RestoreAndReopen(batch) => batch
                .request
                .agents
                .iter()
                .map(|agent| &agent.agent_id)
                .collect(),
            _ => Vec::new(),
        };
        let mut state = self.state.lock().await;
        let epoch = state.runtime_epochs.get(handle).copied();
        let mut issued = BTreeMap::new();
        let origin = provenance.originating_fence;
        for slot in slots {
            state.next_attachment_mutation += 1;
            let next = state.next_attachment_mutation;
            let order = state
                .attachment_order
                .entry((handle.clone(), slot.clone()))
                .or_default();
            let key = (
                origin,
                provenance.runtime.boot_id.clone(),
                operation.to_owned(),
            );
            let sequence = *order.issued.entry(key).or_insert(next);
            issued.insert(slot.clone(), (origin, sequence));
        }
        AttachmentMutation { epoch, issued }
    }

    pub(super) async fn remember_attachment_receipts(
        &self,
        handle: &RuntimeHandle,
        provenance: &crate::wire::v4::MutationProvenance,
        stamp: AttachmentMutation,
        receipt: &HostedMutationReceipt,
        close_target: Option<((RuntimeHandle, AgentSlot), LinkStamp)>,
    ) -> crate::Result<()> {
        use crate::wire::v4::AgentReopenOutcome;

        let mut state = self.state.lock().await;
        if state.runtime_epochs.get(handle).copied() != stamp.epoch {
            return Ok(());
        }
        if let HostedMutationReceipt::PurgeSlot(reply) = receipt {
            let slot = &reply.receipt.slot;
            let key = (handle.clone(), slot.clone());
            if let Some(order) = stamp.issued.get(slot).copied() {
                if state.accept_attachment_order(&key, order, reply.authority_fence) {
                    let link = close_target
                        .and_then(|(target, link_stamp)| state.take_link_at(&target, link_stamp));
                    state.attachment_receipts.remove(&key);
                    state.advance_slot_epoch(&key);
                    drop(state);
                    if let Some(link) = link {
                        link.stop().await;
                    }
                }
            }
            return Ok(());
        }
        let mut record = |slot: &AgentSlot,
                          conversation: &crate::ConversationId,
                          operation: &str,
                          fence,
                          confirmed_stream: Option<uuid::Uuid>| {
            let Some(order) = stamp.issued.get(slot).copied() else {
                return Ok(());
            };
            let key = (handle.clone(), slot.clone());
            let current = state
                .attachment_order
                .get(&key)
                .and_then(|entry| entry.accepted);
            if current.is_some_and(|current| current > order) {
                return Ok(());
            }
            let previous = state.attachment_receipts.get_mut(&key);
            if let Some(previous) = previous.filter(|previous| {
                previous.identity.boot_id == provenance.runtime.boot_id
                    && previous.identity.rt_op_id == operation
            }) {
                if current != Some(order) {
                    return Err(AdapterError::Rejected(
                        "mutation replay changed its originating fence".into(),
                    ));
                }
                if &previous.identity.conversation_id != conversation {
                    return Err(AdapterError::Rejected(
                        "mutation replay changed the attachment conversation".into(),
                    ));
                }
                if let Some(stream) = confirmed_stream {
                    if *previous.stream.get_or_init(|| stream) != stream {
                        return Err(AdapterError::Rejected(
                            "mutation replay changed the pinned output stream".into(),
                        ));
                    }
                }
                if fence > previous.identity.authority_fence {
                    previous.identity.authority_fence = fence;
                    let accepted = state
                        .attachment_order
                        .get_mut(&key)
                        .expect("receipt has an order");
                    accepted.accepted_fence = fence;
                    state.advance_slot_epoch(&key);
                }
                return Ok(());
            }
            if current == Some(order) {
                return Err(AdapterError::Rejected(
                    "mutation replay changed the attachment identity".into(),
                ));
            }
            if !state.accept_attachment_order(&key, order, fence) {
                return Ok(());
            }
            state.advance_slot_epoch(&key);
            let stream = confirmed_stream.map_or_else(Default::default, |stream| {
                Arc::new(std::sync::OnceLock::from(stream))
            });
            state.attachment_receipts.insert(
                key,
                super::AttachmentReceipt {
                    identity: crate::hosted::HostedAttachmentIdentity {
                        runtime: handle.clone(),
                        slot: slot.clone(),
                        authority_fence: fence,
                        boot_id: provenance.runtime.boot_id.clone(),
                        rt_op_id: operation.to_owned(),
                        conversation_id: conversation.clone(),
                        stream_id: None,
                    },
                    stream,
                },
            );
            Ok(())
        };
        match receipt {
            HostedMutationReceipt::OpenComplete(reply) => record(
                &reply.receipt.resources.agent_id,
                &reply.receipt.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                None,
            )?,
            HostedMutationReceipt::PrepareResources(reply) => record(
                &reply.receipt.resources.agent_id,
                &reply.receipt.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                Some(reply.receipt.output_stream_id),
            )?,
            HostedMutationReceipt::Restart(reply) => record(
                &reply.receipt.reopened.agent_id,
                &reply.receipt.reopened.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                None,
            )?,
            HostedMutationReceipt::RestoreAndReopen(reply) => {
                for outcome in &reply.receipt.agents {
                    if let AgentReopenOutcome::Reopened(agent) = outcome {
                        record(
                            &agent.agent_id,
                            &agent.conversation_id,
                            &reply.receipt.rt_op_id,
                            reply.authority_fence,
                            None,
                        )?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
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
        let (mut identity, pinned_stream) = {
            let state = self.state.lock().await;
            let cached = state.attachment_receipts.get(key);
            let order = state.attachment_order.get(key);
            let accepted = order.and_then(|slot| slot.accepted);
            let superseded = supplied_identity.as_ref().is_some_and(|supplied| {
                order.is_some_and(|slot| {
                    slot.issued
                        .iter()
                        .any(|((origin, boot, operation), sequence)| {
                            boot == &supplied.boot_id
                                && operation == &supplied.rt_op_id
                                && accepted.is_some_and(|current| (*origin, *sequence) < current)
                        })
                })
            });
            match cached {
                Some(cached)
                    if cached.identity.conversation_id.0.as_ref() == conversation_id
                        && supplied_identity.as_ref().is_none_or(|supplied| {
                            supplied.boot_id == cached.identity.boot_id
                                && supplied.rt_op_id == cached.identity.rt_op_id
                        }) =>
                {
                    let mut selected = cached.identity.clone();
                    if let Some(supplied) = supplied_identity {
                        if supplied.runtime != key.0
                            || supplied.slot != key.1
                            || supplied.conversation_id != selected.conversation_id
                            || supplied.authority_fence == 0
                        {
                            return Err(AdapterError::Rejected(
                                "attachment differs from the accepted runtime receipt".into(),
                            ));
                        }
                        selected.authority_fence =
                            selected.authority_fence.max(supplied.authority_fence);
                        selected.stream_id = supplied.stream_id;
                    }
                    (Some(selected), Some(Arc::clone(&cached.stream)))
                }
                Some(cached)
                    if !superseded
                        && supplied_identity.as_ref().is_some_and(|supplied| {
                            supplied.authority_fence > cached.identity.authority_fence
                        }) =>
                {
                    (supplied_identity, None)
                }
                None if accepted.is_none() => (supplied_identity, None),
                _ => {
                    return Err(AdapterError::Rejected(
                        "attachment receipt was superseded or purged".into(),
                    ))
                }
            }
        };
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
