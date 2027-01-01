//! Provider lookup and the existing live transport effects.
use super::binding::stop_invalidated_links;
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use cma_sandbox_adapter::hosted_attachment_discovery_policy::{
    attachment_current_order_matches, attachment_fault_replay_refused,
    attachment_pending_order_matches, attachment_previous_receipt_matches,
    attachment_replayed_order, attachment_runtime_epoch_matches, attachment_stream_pin_allowed,
    ReplayedReceiptOrder,
};
pub(super) use cma_sandbox_adapter::hosted_provider_discovery::AttachmentMutation;
use cma_sandbox_adapter::hosted_provider_discovery::{self, DiscoveryRefusal};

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
    // formal: blocked — Reserve the original operation against the live attachment order under one lock. | Tokio lock and Adapter history driver | Project the current epoch and pass the original slots and sequence to reserve_attachment. | hosted::provider_transport::tests::retirement::local_attachment_refusals_release_history_for_fresh_origin
    pub(super) async fn attachment_mutation(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
        provenance: &crate::wire::v4::MutationProvenance,
        operation: &str,
    ) -> crate::Result<AttachmentMutation> {
        let plan = hosted_provider_discovery::attachment_mutation_plan(mutation);
        let mut state = self.state.lock().await;
        let epoch = state.runtime_epochs.get(handle).copied();
        let state = &mut *state;
        hosted_provider_discovery::reserve_attachment(
            &mut state.attachment_order,
            &mut state.next_attachment_mutation,
            handle,
            plan,
            provenance,
            operation,
            epoch,
        )
        .map_err(discovery_error)
    }

    // formal: blocked — Forget only the original unadmitted reservations under the live lock. | Tokio lock and Adapter history driver | Pass the actual epoch and unchanged stamp to forget_unadmitted_attachment. | hosted::provider_transport::tests::retirement::local_attachment_refusals_release_history_for_fresh_origin
    pub(super) async fn forget_unadmitted_attachment(
        &self,
        handle: &RuntimeHandle,
        stamp: &AttachmentMutation,
    ) {
        let mut state = self.state.lock().await;
        let epoch = state.runtime_epochs.get(handle).copied();
        hosted_provider_discovery::forget_unadmitted_attachment(
            &mut state.attachment_order,
            handle,
            stamp,
            epoch,
        );
    }

    // formal: blocked — Correlate and retain the original ordered mutation receipt under the live link lock. | Tokio lock, Wire projection and socket shutdown | Apply the checked replay and attachment identity rules before closing the original links. | hosted::provider_transport::tests::attachment_order::registration::restart_purges_its_own_opening_but_foreign_fault_cannot_cancel_ready
    pub(super) async fn remember_attachment_receipts(
        &self,
        handle: &RuntimeHandle,
        provenance: &crate::wire::v4::MutationProvenance,
        stamp: AttachmentMutation,
        receipt: &HostedMutationReceipt,
    ) -> crate::Result<()> {
        use crate::wire::v4::AgentReopenOutcome;

        let mut state = self.state.lock().await;
        if !attachment_runtime_epoch_matches(
            state.runtime_epochs.get(handle).copied(),
            stamp.epoch(),
        ) {
            return Ok(());
        }
        let mut closed_links = Vec::new();
        let mut record = |slot: &AgentSlot,
                          operation: &str,
                          fence,
                          attachment: Option<(&crate::ConversationId, Option<uuid::Uuid>)>,
                          apply: bool| {
            let order = stamp.issued_order(slot);
            let key = (handle.clone(), slot.clone());
            let current = state
                .attachment_order
                .get(&key)
                .and_then(|entry| entry.accepted);
            let domain = stamp.operation().domain;
            let Some((conversation, confirmed_stream)) = attachment else {
                if order.is_some_and(|order| {
                    let entry = &state.attachment_order[&key];
                    attachment_fault_replay_refused(
                        order,
                        current,
                        state.attachment_receipts.contains_key(&key),
                        entry.pending(domain).map(|_| entry.latest(domain)),
                    )
                }) {
                    return Err(AdapterError::Rejected(
                        "mutation replay changed an attachment to a fault".into(),
                    ));
                }
                if apply {
                    closed_links.extend(state.invalidate_attachment(
                        &key,
                        order,
                        stamp.operation(),
                        fence,
                    ));
                }
                return Ok(());
            };
            let Some(order) = order else {
                return Ok(());
            };
            let entry = &state.attachment_order[&key];
            let pending = attachment_pending_order_matches(
                entry.pending(domain).is_some(),
                entry.latest(domain),
                order,
            );
            let previous = if pending {
                entry.pending(domain)
            } else {
                state.attachment_receipts.get(&key)
            };
            if let Some(previous) = previous.filter(|previous| {
                attachment_previous_receipt_matches(
                    &previous.identity.boot_id,
                    &previous.identity.rt_op_id,
                    &provenance.runtime.boot_id,
                    operation,
                )
            }) {
                match attachment_replayed_order(pending, current, order, entry.latest(domain)) {
                    ReplayedReceiptOrder::Proceed => {}
                    ReplayedReceiptOrder::IgnoreOlder => return Ok(()),
                    ReplayedReceiptOrder::Reject => {
                        return Err(AdapterError::Rejected(
                            "mutation replay changed its originating fence".into(),
                        ))
                    }
                }
                if !cma_sandbox_adapter::sandbox_owner_policy::sandbox_owner_scope_matches(
                    conversation.0.as_ref(),
                    Some(previous.identity.conversation_id.0.as_ref()),
                ) {
                    return Err(AdapterError::Rejected(
                        "mutation replay changed the attachment conversation".into(),
                    ));
                }
                if !apply {
                    return Ok(());
                }
                if let Some(stream) = confirmed_stream {
                    if !attachment_stream_pin_allowed(
                        Some(previous.stream.get_or_init(|| stream).as_u128()),
                        stream.as_u128(),
                    ) {
                        return Err(AdapterError::Rejected(
                            "mutation replay changed the pinned output stream".into(),
                        ));
                    }
                }
                if cma_sandbox_adapter::hosted_attachment_order_policy::attachment_renewal(
                    fence,
                    previous.identity.authority_fence,
                )
                .0
                {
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
                        stamp.operation(),
                        fence,
                    ));
                }
                return Ok(());
            }
            if attachment_current_order_matches(current, order) {
                return Err(AdapterError::Rejected(
                    "mutation replay changed the attachment identity".into(),
                ));
            }
            if !apply
                || !state
                    .attachment_order
                    .get_mut(&key)
                    .expect("issued order")
                    .advance(stamp.operation(), order, fence)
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
                    stamp.operation(),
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

    // formal: blocked — Look up the current task's original receipt and validate it after the state observation. | Tokio task scope and lock | Select the actual retained candidate while locked, then check the same pinned stream and identity after releasing the lock. | hosted::provider_transport::tests::attachment_order::registration::stop_requires_the_agent_fence_domain_to_close_a_proved_link
    pub(super) async fn attachment_identity(
        &self,
        key: &(RuntimeHandle, AgentSlot),
        authority_fence: u64,
        conversation_id: &str,
    ) -> crate::Result<hosted_provider_discovery::SelectedAttachment> {
        use super::super::hosted_control_transport::current_attachment_identity;

        #[cfg(any(test, feature = "test-support"))]
        {
            let mut counts = self.attachment_identity_lookups.lock().unwrap();
            *counts.entry(key.clone()).or_default() += 1;
        }
        let supplied = current_attachment_identity();
        let selected = {
            let state = self.state.lock().await;
            hosted_provider_discovery::select_attachment(
                supplied,
                state.attachment_order.get(key),
                state.attachment_receipts.get(key),
                authority_fence,
                conversation_id,
            )
            .map_err(discovery_error)?
        };
        hosted_provider_discovery::validate_selected_attachment(
            selected,
            key,
            authority_fence,
            conversation_id,
        )
        .map_err(discovery_error)
    }
}

// formal: no decision — Carry the typed refusal over the Layer 3 public error boundary.
fn discovery_error(error: DiscoveryRefusal) -> AdapterError {
    AdapterError::Rejected(error.diagnostic().into())
}
