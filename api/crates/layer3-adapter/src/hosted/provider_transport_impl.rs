use super::*;

#[async_trait::async_trait]
impl super::super::HostedControlTransport for super::ProviderHostedControlTransport {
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
            .receiver_lease(&endpoint)
            .await
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)?;
        let proof = self.capacity_recovery_proof(&endpoint, request).await?;
        proof
            .confirmation
            .validate_for(request)
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::StateUnconfirmed)?;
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
        self.register_link_with_fence(key, epochs, opened, ownership, Some(request.writer_fence))
            .await
            .map_err(|_| crate::agent_capacity_recovery::CapacityRecoveryError::Unavailable)
            .map(|channel| (channel, proof.confirmation))
    }

    async fn open_desktop(
        &self,
        handle: &RuntimeHandle,
    ) -> crate::Result<crate::DesktopConnectionHandle> {
        let endpoint = self.endpoint(handle).await?;
        let stream = match &self.client {
            RuntimeDiscovery::AgentSandbox(_) => Some(
                self.native_stream(&endpoint, RuntimeStreamKind::Desktop)
                    .await?,
            ),
            RuntimeDiscovery::Provider(_) => None,
        };
        let mut request = endpoint
            .desktop()?
            .as_str()
            .into_client_request()
            .map_err(|_| AdapterError::Rejected("runtime desktop request is invalid".into()))?;
        let (name, token) = self.auth_header(&endpoint);
        let mut header = http::HeaderValue::from_str(token)
            .map_err(|_| AdapterError::Rejected("runtime token is not a valid header".into()))?;
        header.set_sensitive(true);
        request.headers_mut().insert(name, header);
        let config = WebSocketConfig {
            max_message_size: Some(8 * 1024 * 1024),
            max_frame_size: Some(8 * 1024 * 1024),
            ..WebSocketConfig::default()
        };
        let connected = async {
            let connection: crate::DesktopConnectionHandle = if let Some(stream) = stream {
                let (socket, _) =
                    tokio_tungstenite::client_async_with_config(request, stream, Some(config))
                        .await?;
                Box::new(TungsteniteDesktopConnection { socket })
            } else {
                let (socket, _) =
                    tokio_tungstenite::connect_async_with_config(request, Some(config), false)
                        .await?;
                Box::new(TungsteniteDesktopConnection { socket })
            };
            Ok::<_, tokio_tungstenite::tungstenite::Error>(connection)
        };
        tokio::time::timeout(CONNECT_DEADLINE, connected)
            .await
            .map_err(|_| AdapterError::Unavailable("runtime desktop connection timed out".into()))?
            .map_err(|_| AdapterError::Unavailable("runtime desktop WebSocket failed".into()))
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
        #[cfg(test)]
        let status_request = matches!(&request, RequestFrame::RuntimeStatus(_));
        #[cfg(test)]
        if status_request {
            Self::test_status_boundary(false);
        }
        let endpoint = crate::file_read_diagnostics::transport(
            request.operation(),
            crate::file_read_diagnostics::TransportPhase::Endpoint,
            self.endpoint(handle),
        )
        .await?;
        let response = self.control(&endpoint, &request).await;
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
        use super::super::hosted_control_transport::{
            current_attachment_identity, observe_attachment_stream,
        };

        let key = (handle.clone(), slot.clone());
        let (cached_identity, pinned_stream) = self
            .state
            .lock()
            .await
            .attachment_receipts
            .get(&key)
            .filter(|cached| cached.identity.conversation_id.0.as_ref() == conversation_id)
            .map(|cached| (Some(cached.identity.clone()), Some(cached.stream.clone())))
            .unwrap_or_default();
        let mut identity = current_attachment_identity().or(cached_identity);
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
            if &identity.runtime != handle
                || &identity.slot != slot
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
        let epochs = self.open_epochs(&key).await;
        let endpoint = self.endpoint(handle).await?;
        let ownership = self.receiver_lease(&endpoint).await?;
        let url = match &identity {
            Some(identity) => endpoint.conversation_for_receipt(identity)?,
            None => endpoint.conversation(slot.as_str())?,
        };
        let socket = self
            .exchange_on_receiver(
                &endpoint,
                ownership.as_ref(),
                ownership.as_ref().map(|_| slot),
                || async {
                    self.check_direct_mutation_receiver(&endpoint).await?;
                    self.connect_url(&endpoint, slot, url, None, RuntimeWorkloadClass::Continuity)
                        .await
                },
            )
            .await?;
        let subscription = match (&self.subscriptions, settings.own_credential) {
            (Some(source), true) => Some(super::super::subscriptions::HostedSubscriptionBinding {
                source: source.clone(),
                sandbox_id: self.binding(handle).await?.sandbox_id,
                runtime: handle.clone(),
                agent: slot.clone(),
            }),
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
        let opened = if let (Some(identity), Some(stream)) = (identity.clone(), pinned_stream) {
            observe_attachment_stream(identity, stream, opening).await?
        } else {
            opening.await?
        };
        let selected_receiver = match &ownership {
            Some(lease) => lease.check_control(self, &endpoint, Some(slot)).await,
            None => self.check_direct_mutation_receiver(&endpoint).await,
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
        self.register_link_with_fence(key, epochs, opened, ownership, Some(authority_fence))
            .await
    }

    async fn retire(&self, handle: &RuntimeHandle) -> crate::Result<()> {
        let links = {
            let mut state = self.state.lock().await;
            let epoch = state.runtime_epochs.entry(handle.clone()).or_default();
            *epoch = epoch.wrapping_add(1);
            state.bindings.remove(handle);
            state
                .attachment_receipts
                .retain(|(runtime, _), _| runtime != handle);
            state.native_http.retain(|(runtime, _), slot| {
                if runtime == handle {
                    slot.cancel();
                    false
                } else {
                    true
                }
            });
            state
                .slot_epochs
                .retain(|(runtime, _), _| runtime != handle);
            let keys: Vec<_> = state
                .links
                .keys()
                .filter(|(runtime, _)| runtime == handle)
                .cloned()
                .collect();
            keys.into_iter()
                .filter_map(|key| state.links.remove(&key))
                .collect::<Vec<_>>()
        };
        for link in links {
            link.stop().await;
        }
        Ok(())
    }
}

struct TungsteniteDesktopConnection<S> {
    socket: tokio_tungstenite::WebSocketStream<S>,
}

#[async_trait::async_trait]
impl<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static>
    crate::DesktopConnection for TungsteniteDesktopConnection<S>
{
    async fn recv(&mut self) -> crate::Result<Option<crate::DesktopFrame>> {
        use futures_util::StreamExt as _;
        let Some(message) = self.socket.next().await else {
            return Ok(None);
        };
        let message = message
            .map_err(|_| AdapterError::Unavailable("runtime desktop stream closed".into()))?;
        Ok(Some(match message {
            tokio_tungstenite::tungstenite::Message::Binary(bytes) => {
                crate::DesktopFrame::Binary(bytes.to_vec())
            }
            tokio_tungstenite::tungstenite::Message::Text(text) => {
                crate::DesktopFrame::Text(text.to_string())
            }
            tokio_tungstenite::tungstenite::Message::Ping(bytes) => {
                crate::DesktopFrame::Ping(bytes.to_vec())
            }
            tokio_tungstenite::tungstenite::Message::Pong(bytes) => {
                crate::DesktopFrame::Pong(bytes.to_vec())
            }
            tokio_tungstenite::tungstenite::Message::Close(_) => crate::DesktopFrame::Close,
            _ => return Ok(None),
        }))
    }

    async fn send(&mut self, frame: crate::DesktopFrame) -> crate::Result<()> {
        use futures_util::SinkExt as _;
        let message = match frame {
            crate::DesktopFrame::Binary(bytes) => {
                tokio_tungstenite::tungstenite::Message::Binary(bytes)
            }
            crate::DesktopFrame::Text(text) => tokio_tungstenite::tungstenite::Message::Text(text),
            crate::DesktopFrame::Ping(bytes) => {
                tokio_tungstenite::tungstenite::Message::Ping(bytes)
            }
            crate::DesktopFrame::Pong(bytes) => {
                tokio_tungstenite::tungstenite::Message::Pong(bytes)
            }
            crate::DesktopFrame::Close => tokio_tungstenite::tungstenite::Message::Close(None),
        };
        self.socket
            .send(message)
            .await
            .map_err(|_| AdapterError::Unavailable("runtime desktop stream closed".into()))
    }
}
