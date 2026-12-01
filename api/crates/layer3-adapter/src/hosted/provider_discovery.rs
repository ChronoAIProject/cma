use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};

pub(super) struct AttachmentMutation {
    epoch: Option<u64>,
    issued: BTreeMap<AgentSlot, (u64, u64)>,
}

pub(super) const ATTACHMENT_OPERATION_HISTORY: usize = 128;

impl AttachmentOrder {
    fn can_issue(&self, key: &(u64, String, String)) -> bool {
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
                key.0 < origin && self.accepted != Some((key.0, issued.sequence))
            })
            .min_by_key(|(key, issued)| (key.0, issued.sequence))
            .map(|(key, _)| key)
    }

    fn issue(&mut self, key: (u64, String, String), sequence: u64) -> Option<u64> {
        let origin = key.0;
        if self.accepted.is_some_and(|accepted| origin < accepted.0) {
            // The accepted origin already orders this historical operation.
            return None;
        }
        if let Some(issued) = self.issued.get_mut(&key) {
            issued.retried = true;
            return Some(issued.sequence);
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
        self.issued.insert(
            key,
            IssuedAttachmentOrder {
                sequence,
                retried: false,
            },
        );
        Some(sequence)
    }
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
        entry.invalidated_link = None;
        entry.issued.retain(|(origin, _, _), _| *origin >= order.0);
        true
    }

    fn invalidate_attachment(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        order: (u64, u64),
        fence: u64,
    ) -> Option<ActiveLink> {
        let entry = self.attachment_order.get_mut(key).expect("issued order");
        let invalidated_link = if entry.accepted == Some(order) {
            if fence <= entry.accepted_fence {
                return None;
            }
            entry.accepted_fence = fence;
            entry.invalidated_link
        } else {
            if !self.accept_attachment_order(key, order, fence) {
                return None;
            }
            self.attachment_receipts.remove(key);
            self.links.get(key).map(|link| link.id)
        };
        self.advance_slot_epoch(key);
        let entry = self.attachment_order.get_mut(key).expect("accepted order");
        entry.invalidated_link = None;
        let link = self
            .links
            .get(key)
            .filter(|link| Some(link.id) == invalidated_link)?;
        if link
            .authority_fence
            .is_some_and(|authority| authority > fence)
        {
            entry.invalidated_link = Some(link.id);
            return None;
        }
        self.links.remove(key)
    }
}

impl ProviderHostedControlTransport {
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
    ) -> crate::Result<AttachmentMutation> {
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
        let operation_key = (
            origin,
            provenance.runtime.boot_id.clone(),
            operation.to_owned(),
        );
        if slots.iter().any(|slot| {
            state
                .attachment_order
                .get(&(handle.clone(), (*slot).clone()))
                .is_some_and(|order| !order.can_issue(&operation_key))
        }) {
            return Err(AdapterError::Rejected(
                "attachment mutation history cannot order this operation at its originating fence"
                    .into(),
            ));
        }
        for slot in slots {
            state.next_attachment_mutation += 1;
            let next = state.next_attachment_mutation;
            let order = state
                .attachment_order
                .entry((handle.clone(), slot.clone()))
                .or_default();
            if let Some(sequence) = order.issue(operation_key.clone(), next) {
                issued.insert(slot.clone(), (origin, sequence));
            }
        }
        Ok(AttachmentMutation { epoch, issued })
    }

    pub(super) async fn forget_unadmitted_attachment(
        &self,
        handle: &RuntimeHandle,
        provenance: &crate::wire::v4::MutationProvenance,
        operation: &str,
        stamp: &AttachmentMutation,
    ) {
        let mut state = self.state.lock().await;
        if state.runtime_epochs.get(handle).copied() != stamp.epoch {
            return;
        }
        let operation_key = (
            provenance.originating_fence,
            provenance.runtime.boot_id.clone(),
            operation.to_owned(),
        );
        for (slot, order) in &stamp.issued {
            if let std::collections::btree_map::Entry::Occupied(mut slot) =
                state.attachment_order.entry((handle.clone(), slot.clone()))
            {
                let entry = slot.get_mut();
                // A concurrent retry may have received a reply or caused the effect.
                if entry.accepted != Some(*order)
                    && entry
                        .issued
                        .get(&operation_key)
                        .is_some_and(|issued| !issued.retried && issued.sequence == order.1)
                {
                    entry.issued.remove(&operation_key);
                }
                if entry.issued.is_empty()
                    && entry.accepted.is_none()
                    && entry.forgotten_through.is_none()
                {
                    slot.remove();
                }
            }
        }
    }

    pub(super) async fn remember_attachment_receipts(
        &self,
        handle: &RuntimeHandle,
        provenance: &crate::wire::v4::MutationProvenance,
        stamp: AttachmentMutation,
        receipt: &HostedMutationReceipt,
    ) -> crate::Result<()> {
        use crate::wire::v4::AgentReopenOutcome;

        let mut state = self.state.lock().await;
        if state.runtime_epochs.get(handle).copied() != stamp.epoch {
            return Ok(());
        }
        let mut closed_links = Vec::new();
        let mut record = |slot: &AgentSlot,
                          operation: &str,
                          fence,
                          attachment: Option<(&crate::ConversationId, Option<uuid::Uuid>)>,
                          apply: bool| {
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
            let Some((conversation, confirmed_stream)) = attachment else {
                if current == Some(order) && state.attachment_receipts.contains_key(&key) {
                    return Err(AdapterError::Rejected(
                        "mutation replay changed an attachment to a fault".into(),
                    ));
                }
                if apply {
                    closed_links.extend(state.invalidate_attachment(&key, order, fence));
                }
                return Ok(());
            };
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
                if !apply {
                    return Ok(());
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
            if !apply || !state.accept_attachment_order(&key, order, fence) {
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
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                Some((&reply.receipt.conversation_id, None)),
                true,
            )?,
            HostedMutationReceipt::PrepareResources(reply) => record(
                &reply.receipt.resources.agent_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                Some((
                    &reply.receipt.conversation_id,
                    Some(reply.receipt.output_stream_id),
                )),
                true,
            )?,
            HostedMutationReceipt::Restart(reply) => record(
                &reply.receipt.reopened.agent_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                Some((&reply.receipt.reopened.conversation_id, None)),
                true,
            )?,
            HostedMutationReceipt::PurgeSlot(reply) => record(
                &reply.receipt.slot,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
                None,
                true,
            )?,
            HostedMutationReceipt::RestoreAndReopen(reply) => {
                for apply in [false, true] {
                    for outcome in &reply.receipt.agents {
                        let (slot, attachment) = match outcome {
                            AgentReopenOutcome::Reopened(agent) => {
                                (&agent.agent_id, Some((&agent.conversation_id, None)))
                            }
                            AgentReopenOutcome::AgentFault(fault) => (&fault.agent_id, None),
                        };
                        record(
                            slot,
                            &reply.receipt.rt_op_id,
                            reply.authority_fence,
                            attachment,
                            apply,
                        )?;
                    }
                }
            }
            _ => {}
        }
        drop(state);
        for link in closed_links {
            link.stop().await;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosted::HostedControlTransport;

    #[tokio::test]
    async fn same_fence_history_refuses_ambiguity_and_reserves_newer_origins() {
        let mut order = AttachmentOrder::default();
        let (mut open, _) = super::super::open::open_fixture();
        let provenance = open.provenance.as_ref().unwrap();
        let key = |origin, operation| {
            (
                origin,
                provenance.runtime.boot_id.clone(),
                format!("{operation:064x}"),
            )
        };
        order.accepted = Some((7, 1));
        assert_eq!(order.issue(key(7, 1), 1), Some(1));
        for sequence in 2..=ATTACHMENT_OPERATION_HISTORY as u64 {
            assert!(order.can_issue(&key(7, sequence)));
            assert_eq!(order.issue(key(7, sequence), sequence), Some(sequence));
        }
        assert!(!order.can_issue(&key(7, 300)));
        assert!(order.can_issue(&key(7, 1)));
        assert_eq!(order.issue(key(7, 1), 301), Some(1));
        assert!(order.can_issue(&key(8, 302)));
        assert_eq!(order.issue(key(8, 302), 302), Some(302));
        assert_eq!(order.forgotten_through, Some(7));
        assert!(!order.can_issue(&key(7, 2)));
        assert_eq!(order.issued.len(), ATTACHMENT_OPERATION_HISTORY);

        let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let transport =
            ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
                format!("http://{}", provider.local_addr().unwrap()),
                "fixture",
            ))
            .unwrap();
        let handle = RuntimeHandle::new("runtime-1");
        transport
            .bind_runtime(&handle, &provenance.runtime.sandbox_id)
            .await
            .unwrap();
        transport.state.lock().await.attachment_order.insert(
            (handle.clone(), open.request.resources.agent_id.clone()),
            order,
        );
        open.request.rt_op_id = format!("{:064x}", 300);
        assert!(
            matches!(transport.mutate(&handle, &HostedMutation::OpenComplete(open)).await,
            Err(AdapterError::Rejected(message)) if message.contains("attachment mutation history"))
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), provider.accept())
                .await
                .is_err()
        );
    }
}
