use super::binding::stop_invalidated_links;
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use cma_sandbox_adapter::hosted_provider_attachment_scan::{
    attachment_boot_id_allowed, attachment_orders_allow_issue, first_attachment_receipt,
};

pub(super) struct AttachmentMutation {
    epoch: Option<u64>,
    operation: AttachmentOperation,
    issued: BTreeMap<AgentSlot, (u64, u64)>,
    _active: Vec<Arc<()>>,
}

impl ProviderHostedControlTransport {
    pub(super) async fn endpoint(&self, handle: &RuntimeHandle) -> crate::Result<RuntimeEndpoint> {
        self.endpoint_for(handle, native_pool::NativeHttpLane::Control)
            .await
    }

    pub(super) async fn endpoint_for(
        &self,
        handle: &RuntimeHandle,
        lane: native_pool::NativeHttpLane,
    ) -> crate::Result<RuntimeEndpoint> {
        match &self.client {
            RuntimeDiscovery::Provider(client) => {
                let advertised = client.endpoint(handle.as_str(), SUPERVISOR_PORT).await?;
                RuntimeEndpoint::parse(client.base_url(), &advertised.endpoint)
            }
            RuntimeDiscovery::AgentSandbox(client) => {
                let (identity, cached) = self.native_endpoint_state_for(handle, lane).await;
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
        let mut active = Vec::new();
        let origin = provenance.originating_fence;
        let operation_key = AttachmentOperation {
            domain: match mutation {
                HostedMutation::RestoreAndReopen(_) => AttachmentDomain::Sandbox,
                _ => AttachmentDomain::Agent,
            },
            origin,
            boot: provenance.runtime.boot_id.clone(),
            operation: operation.to_owned(),
        };
        let orders: Vec<_> = slots.iter().map(|slot| {
            state
                .attachment_order
                .get(&(handle.clone(), (*slot).clone()))
                .map(|order| order.can_issue(&operation_key))
        }).collect();
        if !attachment_orders_allow_issue(&orders) {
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
            if let Some((sequence, reservation)) = order.issue(operation_key.clone(), next) {
                issued.insert(slot.clone(), (origin, sequence));
                active.push(reservation);
            }
        }
        Ok(AttachmentMutation {
            epoch,
            operation: operation_key,
            issued,
            _active: active,
        })
    }

    pub(super) async fn forget_unadmitted_attachment(
        &self,
        handle: &RuntimeHandle,
        stamp: &AttachmentMutation,
    ) {
        let mut state = self.state.lock().await;
        if state.runtime_epochs.get(handle).copied() != stamp.epoch {
            return;
        }
        for (slot, order) in &stamp.issued {
            if let std::collections::btree_map::Entry::Occupied(mut slot) =
                state.attachment_order.entry((handle.clone(), slot.clone()))
            {
                let entry = slot.get_mut();
                // A concurrent retry may have received a reply or caused the effect.
                if entry.accepted != Some(*order)
                    && entry
                        .issued
                        .get(&stamp.operation)
                        .is_some_and(|issued| !issued.retried && issued.sequence == order.1)
                {
                    entry.issued.remove(&stamp.operation);
                }
                if entry.issued.is_empty()
                    && entry.accepted.is_none()
                    && !entry.has_forgotten_operations()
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
            let order = stamp.issued.get(slot).copied();
            let key = (handle.clone(), slot.clone());
            let current = state
                .attachment_order
                .get(&key)
                .and_then(|entry| entry.accepted);
            let domain = stamp.operation.domain;
            let Some((conversation, confirmed_stream)) = attachment else {
                if order.is_some_and(|order| {
                    let entry = &state.attachment_order[&key];
                    (current == Some(order) && state.attachment_receipts.contains_key(&key))
                        || (entry.latest(domain) == order && entry.pending(domain).is_some())
                }) {
                    return Err(AdapterError::Rejected(
                        "mutation replay changed an attachment to a fault".into(),
                    ));
                }
                if apply {
                    closed_links.extend(state.invalidate_attachment(
                        &key,
                        order,
                        &stamp.operation,
                        fence,
                    ));
                }
                return Ok(());
            };
            let Some(order) = order else {
                return Ok(());
            };
            let entry = &state.attachment_order[&key];
            let pending = entry.latest(domain) == order && entry.pending(domain).is_some();
            let previous = if pending {
                entry.pending(domain)
            } else {
                state.attachment_receipts.get(&key)
            };
            if let Some(previous) = previous.filter(|previous| {
                previous.identity.boot_id == provenance.runtime.boot_id
                    && previous.identity.rt_op_id == operation
            }) {
                if !pending && current.is_some() && current != Some(order) {
                    if order < entry.latest(domain) {
                        return Ok(());
                    }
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
                    let entry = state
                        .attachment_order
                        .get_mut(&key)
                        .expect("receipt has an order");
                    entry.renew(domain, fence);
                    if pending {
                        entry.raise_pending_authority(domain, fence);
                    } else {
                        state
                            .attachment_receipts
                            .get_mut(&key)
                            .unwrap()
                            .identity
                            .authority_fence = fence;
                        state.advance_slot_epoch(&key);
                    }
                }
                if !pending {
                    closed_links.extend(state.take_covered_invalidated_link(
                        &key,
                        &stamp.operation,
                        fence,
                    ));
                }
                return Ok(());
            }
            if current == Some(order) {
                return Err(AdapterError::Rejected(
                    "mutation replay changed the attachment identity".into(),
                ));
            }
            if !apply
                || !state
                    .attachment_order
                    .get_mut(&key)
                    .expect("issued order")
                    .advance(&stamp.operation, order, fence)
            {
                return Ok(());
            }
            let stream = confirmed_stream.map_or_else(Default::default, |stream| {
                Arc::new(std::sync::OnceLock::from(stream))
            });
            let receipt = super::AttachmentReceipt {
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
            };
            let needs_confirmation =
                state.links.contains_key(&key) || state.needs_attachment_proof(&key, domain);
            let entry = state.attachment_order.get_mut(&key).unwrap();
            if needs_confirmation {
                entry.remember_pending(domain, receipt);
            } else {
                entry.select(domain);
                state.advance_slot_epoch(&key);
                closed_links.extend(state.take_covered_invalidated_link(
                    &key,
                    &stamp.operation,
                    fence,
                ));
                state.attachment_receipts.insert(key, receipt);
            }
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
        stop_invalidated_links(closed_links).await;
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

        #[cfg(any(test, feature = "test-support"))]
        {
            let mut counts = self.attachment_identity_lookups.lock().unwrap();
            *counts.entry(key.clone()).or_default() += 1;
        }

        let supplied_identity = current_attachment_identity();
        let (mut identity, pinned_stream) = {
            let state = self.state.lock().await;
            let order = state.attachment_order.get(key);
            // A caller carrying its durable identity selects that exact candidate.
            // Legacy unqualified reconnect can try a successor in the selected domain.
            let cached = state.attachment_receipts.get(key);
            match supplied_identity {
                Some(mut supplied) => {
                    let candidates = [
                        cached,
                        order.and_then(|order| order.pending(AttachmentDomain::Sandbox)),
                        order.and_then(|order| order.pending(AttachmentDomain::Agent)),
                    ];
                    let identities = candidates.map(|candidate| {
                        candidate.map(|entry| (entry.identity.boot_id.as_str(), entry.identity.rt_op_id.as_str()))
                    });
                    let local = first_attachment_receipt(&identities, &supplied.boot_id, &supplied.rt_op_id)
                        .and_then(|index| candidates[index]);
                    if let Some(entry) = local {
                        if supplied.conversation_id != entry.identity.conversation_id
                            || supplied.authority_fence == 0
                        {
                            return Err(AdapterError::Rejected(
                                "attachment differs from the accepted runtime receipt".into(),
                            ));
                        }
                        supplied.authority_fence =
                            supplied.authority_fence.max(entry.identity.authority_fence);
                    } else if order.is_some_and(|slot| slot.settled(&supplied)) {
                        return Err(AdapterError::Rejected(
                            "attachment receipt was superseded or purged".into(),
                        ));
                    }
                    (Some(supplied), local.map(|entry| Arc::clone(&entry.stream)))
                }
                None => {
                    let candidate = order
                        .and_then(|slot| slot.pending(slot.selected_domain?))
                        .filter(|pending| {
                            pending.identity.conversation_id.0.as_ref() == conversation_id
                                && pending.identity.authority_fence <= authority_fence
                        });
                    match candidate.or(cached) {
                        Some(entry) => (
                            Some(entry.identity.clone()),
                            Some(Arc::clone(&entry.stream)),
                        ),
                        None if order.and_then(|slot| slot.accepted).is_none() => (None, None),
                        None => {
                            return Err(AdapterError::Rejected(
                                "attachment receipt was superseded or purged".into(),
                            ))
                        }
                    }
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
                || !attachment_boot_id_allowed(identity.boot_id.as_bytes())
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
