use super::super::retained_output_identity::{RetainedFailure, retained_recovery_error};
use super::*;

#[path = "provider_transport_impl/desktop_connection.rs"]
mod desktop_connection;

// formal: no decision — Project each adapter error to its own retained failure tag for hosted::retained_output_identity::retained_recovery_error.
fn retained_failure_kind(error: &crate::AdapterError) -> RetainedFailure {
    use crate::AdapterError;
    match error {
        AdapterError::PromptNotWritten(_) => RetainedFailure::PromptNotWritten,
        AdapterError::InputAuthorityUnavailable(_) => RetainedFailure::InputAuthorityUnavailable,
        AdapterError::Unavailable(_) => RetainedFailure::Unavailable,
        AdapterError::DesktopStarting => RetainedFailure::DesktopStarting,
        AdapterError::DesktopFailed => RetainedFailure::DesktopFailed,
        AdapterError::NativeClaimNotReady(_) => RetainedFailure::NativeClaimNotReady,
        AdapterError::Rejected(_) => RetainedFailure::Rejected,
        AdapterError::InitializeWorkspaceDiscarded(_) => {
            RetainedFailure::InitializeWorkspaceDiscarded
        }
        AdapterError::AdmittedSandboxSpecDrift => RetainedFailure::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift => RetainedFailure::NativePoolConfigurationDrift,
        AdapterError::NativePoolBindingUidMismatch => RetainedFailure::NativePoolBindingUidMismatch,
        AdapterError::NativePoolTargetWatermarkDrift => {
            RetainedFailure::NativePoolTargetWatermarkDrift
        }
        AdapterError::NativePoolTargetSuperseded => RetainedFailure::NativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim => {
            RetainedFailure::NativePoolDrainUnrecordedClaim
        }
        AdapterError::NativePoolDrainAttachedMember => {
            RetainedFailure::NativePoolDrainAttachedMember
        }
        AdapterError::NativePoolDefinitionAbsent { .. } => {
            RetainedFailure::NativePoolDefinitionAbsent
        }
        AdapterError::AccessRevoked => RetainedFailure::AccessRevoked,
        AdapterError::StaleFence { .. } => RetainedFailure::StaleFence,
        AdapterError::SkillUpgradeRefused(_) => RetainedFailure::SkillUpgradeRefused,
        AdapterError::OperationIdentityConflict(_) => RetainedFailure::OperationIdentityConflict,
        AdapterError::RuntimeLedgerHold(_) => RetainedFailure::RuntimeLedgerHold,
        AdapterError::RuntimeStartupHold(_) => RetainedFailure::RuntimeStartupHold,
        AdapterError::AtCapacity(_) => RetainedFailure::AtCapacity,
        AdapterError::TransactionCleanupCapacityExhausted => {
            RetainedFailure::TransactionCleanupCapacityExhausted
        }
        AdapterError::RuntimeCapacity(_) => RetainedFailure::RuntimeCapacity,
        AdapterError::Unsupported(_) => RetainedFailure::Unsupported,
        AdapterError::RuntimeContractMismatch(_) => RetainedFailure::RuntimeContractMismatch,
        AdapterError::RuntimeTargetStartupExited(_) => RetainedFailure::RuntimeTargetStartupExited,
    }
}

#[async_trait::async_trait]
impl super::super::HostedControlTransport for super::ProviderHostedControlTransport {
    async fn read_sandbox_owner_watermark(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerWatermark> {
        self.request_sandbox_owner_watermark(handle, receiver).await
    }

    async fn prepare_revive_receiver(
        &self,
        handle: &RuntimeHandle,
        receiver: &crate::wire::v4::RuntimeIdentity,
    ) -> crate::Result<Option<Box<dyn crate::PreparedReviveScope>>> {
        Ok(self
            .prepare_revive_receiver_streams(handle, receiver)
            .await?
            .map(|scope| Box::new(scope) as Box<dyn crate::PreparedReviveScope>))
    }

    async fn challenge_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        owner: &crate::owner_protocol::SandboxTransportOwner,
        startup_receiver: bool,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerChallenge> {
        self.request_sandbox_owner_challenge(handle, owner, startup_receiver)
            .await
    }

    async fn confirm_sandbox_owner(
        &self,
        handle: &RuntimeHandle,
        confirmation: &crate::owner_protocol::SandboxOwnerConfirmation,
    ) -> crate::Result<crate::owner_protocol::SandboxOwnerAcknowledgement> {
        self.acknowledge_sandbox_owner(handle, confirmation).await
    }

    async fn read_open_agent_notice(
        &self,
        handle: &RuntimeHandle,
        request: &crate::wire::v4::ReadOpenAgentNoticeRequest,
    ) -> crate::Result<crate::wire::v4::ReadOpenAgentNoticeResponse> {
        self.read_pending_open_notice(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &crate::hosted::HostedMutation,
    ) -> crate::Result<crate::hosted::HostedMutationReceipt> {
        let (fence, operation, _) = request.authority();
        super::super::startup_timing::with_operation(operation, fence, self.mutate(handle, request))
            .await
    }

    fn stale_turn_producer(&self) -> Option<&dyn crate::stale_turn::StaleTurnProducer> {
        self.qualified_stale_turn_producer()
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> crate::Result<crate::RuntimeStartupPolicyObservation> {
        self.verify_retained_policy(handle, readback).await
    }

    async fn challenge_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        binding: &crate::agent_sandbox::PodBinding,
        owner: &crate::owner_protocol::TransportOwner,
    ) -> crate::Result<bool> {
        self.challenge_native_receiver(handle, binding, owner).await
    }

    async fn probe_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &crate::provider::ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        owner: &crate::owner_protocol::TransportOwner,
        expected_uid: Option<&str>,
    ) -> crate::Result<crate::RetirementReceiverProbe> {
        self.probe_owned_retirement_receiver(handle, request, home, owner, expected_uid)
            .await
    }

    fn desktop_ownership(&self) -> Option<&dyn crate::desktop_ownership::DesktopOwnedRuntime> {
        Some(self)
    }
    async fn reattach_existing_capacity_recovery(
        &self,
        request: &crate::agent_capacity_recovery::CapacityRecoveryRequest,
        updates: tokio::sync::mpsc::Sender<crate::ConversationUpdate>,
    ) -> Result<
        (
            crate::ConversationChannel,
            crate::agent_capacity_recovery::CapacityRecoveryConfirmation,
        ),
        crate::agent_capacity_recovery::CapacityRecoveryError,
    > {
        request
            .validate()
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::IdentityConflict)?;
        // Close/retire during any discovery or attachment await must invalidate
        // this attempt before it can replace a newer registered conversation.
        let key = (
            request.target.runtime.clone(),
            crate::AgentSlot::new(&request.target.agent_id),
        );
        let epochs = self.open_epochs(&key).await;
        let endpoint = self
            .endpoint(&request.target.runtime)
            .await
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)?;
        let ownership = self
            .acquire_receiver_lease(&endpoint, None)
            .await
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)?;
        let proof = self.capacity_recovery_proof(&endpoint, request).await?;
        proof
            .confirmation
            .validate_for(request)
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::StateUnconfirmed)?;
        let native_approval = match &proof.confirmation.native_state {
            crate::agent_capacity_recovery::ConfirmedAgentState::WaitingApproval { approval_id, .. } => {
                Some(approval_id.as_str())
            }
            _ => None,
        };
        super::super::hosted_control_transport::check_retained_control_output(
            &proof.confirmation.output,
            None,
            Some(native_approval),
        )
        .await
        .map_err(|error| {
            use crate::agent_capacity_recovery::CapacityRecoveryError;
            retained_recovery_error(
                retained_failure_kind(&error),
                CapacityRecoveryError::IdentityConflict,
                CapacityRecoveryError::Unavailable,
            )
        })?;
        let recovered_prompt = match &proof.confirmation.native_state {
            crate::agent_capacity_recovery::ConfirmedAgentState::Idle => None,
            crate::agent_capacity_recovery::ConfirmedAgentState::Working { prompt_id }
            | crate::agent_capacity_recovery::ConfirmedAgentState::WaitingApproval {
                prompt_id,
                ..
            } => crate::PromptIdentity::parse(prompt_id),
        };
        if request.target.active_turn.is_some() && recovered_prompt.is_none() {
            return Err(crate::agent_capacity_recovery::CapacityRecoveryError::StateUnconfirmed);
        }
        let socket_url = endpoint
            .conversation_for_capacity_recovery(&request.target.agent_id, &request.challenge)
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)?;
        let socket = self
            .connect_url(
                &endpoint,
                &crate::AgentSlot::new(&request.target.agent_id),
                socket_url,
                None,
                RuntimeWorkloadClass::Continuity,
            )
            .await
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)?;
        let settings = super::HostedAgentOpenSettings {
            coordinated_ingress: true,
            retained_json: true,
            bounded_raw_output: true,
            bounded_permission_state: true,
            output_json_budget: true,
            shared_runtime_output: true,
            already_initialized_error: Some(serde_json::json!({
                "code": -32603,
                "message": "Internal error",
                "data": { "details": "Already initialized" },
            })),
            open_completion: None,
            context_refresh: None,
            permission_mode: None,
            retained_settings: None,
            own_credential: false,
            channel_tool: None,
            provider_tool: None,
            access_tool: None,
            recovered_prompt,
            recovered_context_sequence: None,
        };
        let opened = Bridge::open_with_relay_policy(
            socket,
            &request.target.agent_id,
            proof.cwd,
            (settings, None, (true, None)),
            Some(request.target.conversation_id.clone()),
            match &proof.confirmation.native_state {
                crate::agent_capacity_recovery::ConfirmedAgentState::Idle => None,
                crate::agent_capacity_recovery::ConfirmedAgentState::Working { prompt_id }
                | crate::agent_capacity_recovery::ConfirmedAgentState::WaitingApproval {
                    prompt_id,
                    ..
                } => crate::PromptIdentity::parse(prompt_id),
            },
            updates,
        )
        .await
        .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)?;
        if opened.channel.conversation_id.as_deref()
            != Some(request.target.conversation_id.as_str())
        {
            opened.bridge.retire().await;
            opened.reader.abort();
            opened.relay.abort();
            return Err(crate::agent_capacity_recovery::CapacityRecoveryError::IdentityConflict);
        }
        self.register_link_with_fence(
            key,
            epochs,
            opened,
            ownership.map(ownership::AcquiredLease::into_arc),
            Some(LinkAuthority {
                fence: request.writer_fence,
                receipt_domain: None,
            }),
            None,
        )
        .await
        .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)
        .map(|channel| (channel, proof.confirmation))
    }

    async fn open_desktop(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        desktop_connection::open_desktop_connection(self, handle).await
    }

    async fn inspect_native_status(
        &self,
        inspection: &super::super::NativeStatusInspection<'_>,
    ) -> crate::Result<Option<crate::RuntimeInspection>> {
        self.inspect_reused_native_status(inspection).await
    }

    async fn bind_runtime(&self, handle: &RuntimeHandle, sandbox_id: &str) -> crate::Result<()> {
        self.bind_sandbox(handle, sandbox_id).await
    }

    async fn bind_native_runtime(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        request_sha256: &str,
    ) -> crate::Result<()> {
        self.bind_native_identity(handle, sandbox_id, request_sha256)
            .await
    }

    async fn prove_native_runtime_boot(
        &self,
        handle: &RuntimeHandle,
        pod: &crate::agent_sandbox::PodBinding,
        digest: &str,
        request: &crate::RuntimeStatusRequest,
        boot_id: &str,
    ) -> crate::Result<()> {
        self.read_native_boot_before_publication(handle, pod, digest, request, boot_id)
            .await
    }

    async fn publish_native_runtime(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        digest: &str,
        publish: &mut (dyn FnMut() -> crate::Result<()> + Send),
    ) -> crate::Result<()> {
        self.publish_native_identity(handle, sandbox_id, digest, publish)
            .await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        if let Some(router) = &self.owner_router {
            if let Some(response) = router.route(handle, &request).await {
                return response;
            }
        }
        let status_request = matches!(&request, RequestFrame::RuntimeStatus(_));
        #[cfg(test)]
        if status_request {
            Self::test_status_boundary(false);
        }
        let lane = if status_request {
            native_pool::NativeHttpLane::Status
        } else {
            native_pool::NativeHttpLane::Control
        };
        let endpoint = crate::file_read_diagnostics::transport(
            request.operation(),
            crate::file_read_diagnostics::TransportPhase::Endpoint,
            self.endpoint_for(handle, lane),
        )
        .await?;
        let response = self.control_for(Some(handle), &endpoint, &request).await;
        #[cfg(test)]
        if status_request && response.is_ok() {
            Self::test_status_boundary(true);
        }
        response
    }

    async fn exchange_bound_file_read(
        &self,
        handle: &RuntimeHandle,
        pod: &crate::agent_sandbox::PodBinding,
        request_sha256: &str,
        request: crate::AgentFileReadRequest,
    ) -> crate::Result<Option<ResponseFrame>> {
        if self.native_transport == NativeRuntimeTransport::Direct {
            return Ok(None);
        }
        let endpoint = crate::file_read_diagnostics::transport(
            crate::wire::WireOperation::ReadAgentFile,
            crate::file_read_diagnostics::TransportPhase::Endpoint,
            self.endpoint(handle),
        )
        .await?;
        if !endpoint
            .native_binding()
            .is_some_and(|(runtime, observed)| runtime == handle && observed == pod)
            || !endpoint.native_identity().is_some_and(|identity| {
                identity.sandbox_id.as_deref() == Some(request.sandbox_id.as_str())
                    && identity.request_sha256.as_deref() == Some(request_sha256)
            })
        {
            return Err(AdapterError::Rejected(
                "runtime file read endpoint binding changed".into(),
            ));
        }
        self.control_bound_file_read(&endpoint, request)
            .await
            .map(Some)
    }

    async fn export_agent_history(
        &self,
        handle: &RuntimeHandle,
        agent: &AgentSlot,
    ) -> crate::Result<Vec<u8>> {
        ProviderHostedControlTransport::export_agent_history(self, handle, agent).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        cwd: &str,
        mut settings: HostedAgentOpenSettings,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> crate::Result<ConversationChannel> {
        super::super::acp_session_identity::validate(conversation_id)?;
        if authority_fence == 0 || !std::path::Path::new(cwd).is_absolute() {
            return Err(AdapterError::Rejected(
                "invalid retained attachment authority".into(),
            ));
        }
        use super::super::hosted_control_transport::observe_attachment_stream;

        let key = (handle.clone(), slot.clone());
        let (epochs, orders, (_opening_guard, mut retired)) = {
            let mut state = self.state.lock().await;
            let epochs = (
                state.runtime_epochs.get(&key.0).copied().unwrap_or(0),
                state.slot_epochs.get(&key).copied().unwrap_or(0),
            );
            (
                epochs,
                state
                    .attachment_order
                    .get(&key)
                    .map(AttachmentOrder::latest_orders)
                    .unwrap_or_default(),
                native_transport::ephemeral::register_opening_attachment(&mut state, handle),
            )
        };
        let open_phase = async {
            let (identity, pinned_stream) = self
                .attachment_identity(&key, authority_fence, conversation_id)
                .await?;
            let endpoint = self.endpoint(handle).await?;
            let ownership = self.acquire_receiver_lease(&endpoint, None).await?;
            let url = match &identity {
                Some(identity) => endpoint.conversation_for_receipt(identity)?,
                None => endpoint.conversation(slot.as_str())?,
            };
            let socket = self
                .exchange_on_receiver(
                    &endpoint,
                    ownership.as_ref().map(ownership::AcquiredLease::as_lease),
                    ownership.as_ref().map(|_| slot),
                    || async {
                        self.check_direct_mutation_receiver(&endpoint).await?;
                        self.connect_url(
                            &endpoint,
                            slot,
                            url,
                            None,
                            RuntimeWorkloadClass::Continuity,
                        )
                        .await
                    },
                )
                .await?;
            let subscription = match (&self.subscriptions, settings.own_credential) {
                (Some(source), true) => {
                    Some(super::super::subscriptions::HostedSubscriptionBinding {
                        source: source.clone(),
                        sandbox_id: self.binding(handle).await?.sandbox_id,
                        runtime: handle.clone(),
                        agent: slot.clone(),
                    })
                }
                _ => None,
            };
            self.pin_output_policy(&mut settings);
            let prompt = settings.recovered_prompt.take();
            let trace_identity = identity
                .as_ref()
                .map_or(conversation_id, |value| value.rt_op_id.as_str());
            let opening = super::super::startup_timing::with_operation(
                trace_identity,
                authority_fence,
                Bridge::open_with_relay_policy(
                    socket,
                    slot.as_str(),
                    cwd.to_owned(),
                    (settings, subscription, (self.bounded_update_relay, None)),
                    Some(conversation_id.to_owned()),
                    prompt,
                    updates,
                ),
            );
            let (opened, verified) = if let Some(identity) = identity.as_ref() {
                let unseen_at = pinned_stream.is_none().then_some(orders);
                let stream = pinned_stream.unwrap_or_default();
                let opened =
                    observe_attachment_stream(identity.clone(), stream.clone(), opening).await?;
                (
                    opened,
                    Some(VerifiedAttachment {
                        receipt: AttachmentReceipt {
                            identity: identity.clone(),
                            stream,
                        },
                        unseen_at,
                    }),
                )
            } else {
                (opening.await?, None)
            };
            Ok::<_, AdapterError>((endpoint, ownership, opened, verified))
        };
        let retired_error =
            || AdapterError::Unavailable("agent link was closed or retired while opening".into());
        let (endpoint, ownership, opened, verified_stream) = tokio::select! { biased;
            _ = retired.wait_for(|cancelled| *cancelled) => return Err(retired_error()),
            result = open_phase => result?,
        };
        let receiver_check = async {
            match &ownership {
                Some(lease) => {
                    lease
                        .as_lease()
                        .check_control(self, &endpoint, Some(slot))
                        .await
                }
                None => self.check_direct_mutation_receiver(&endpoint).await,
            }
        };
        let selected_receiver = tokio::select! { biased;
            _ = retired.wait_for(|cancelled| *cancelled) => Err(retired_error()),
            result = receiver_check => result,
        };
        let exact_attachment = selected_receiver.and_then(|()| {
            if opened.channel.conversation_id.as_deref() == Some(conversation_id) {
                Ok(())
            } else {
                Err(AdapterError::Rejected(
                    "runtime attached another conversation".into(),
                ))
            }
        });
        if let Err(error) = exact_attachment {
            opened.bridge.retire().await;
            opened.reader.abort();
            opened.relay.abort();
            return Err(error);
        }
        self.register_link_with_fence(
            key,
            epochs,
            opened,
            ownership.map(ownership::AcquiredLease::into_arc),
            Some(LinkAuthority {
                fence: authority_fence,
                receipt_domain: None,
            }),
            verified_stream,
        )
        .await
    }

    async fn retire(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        self.retire_runtime(handle).await
    }

    async fn release_idle_transport(&self, handle: &RuntimeHandle) {
        self.release_idle_native_http(handle).await;
    }
}
