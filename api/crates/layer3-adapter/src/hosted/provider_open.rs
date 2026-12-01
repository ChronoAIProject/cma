//! Route fenced mutations through the selected authenticated runtime.
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::FencedReceipt;

impl ProviderHostedControlTransport {
    pub(in crate::hosted) async fn mutate(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
    ) -> crate::Result<HostedMutationReceipt> {
        let (fence, operation_id, provenance) = mutation.authority();
        let provenance = provenance
            .filter(|provenance| {
                provenance.originating_fence != 0 && provenance.originating_fence <= fence
            })
            .ok_or_else(|| {
                AdapterError::Rejected("runtime mutation provenance is missing or invalid".into())
            })?;
        if !super::super::reply::valid_sha256(operation_id) {
            return Err(AdapterError::Rejected(
                "runtime mutation operation ID is invalid".into(),
            ));
        }
        let slot = mutation.slot();
        let close_target = match mutation {
            HostedMutation::Stop(_) | HostedMutation::PurgeSlot(_) => {
                let key = (handle.clone(), slot.expect("slot-scoped mutation").clone());
                self.mutation_close_stamp(&key, provenance.originating_fence)
                    .await
                    .map(|stamp| (key, stamp))
            }
            _ => None,
        };
        let receipt = self.mutation_receipt(handle, mutation, provenance).await?;
        if matches!(mutation, HostedMutation::OpenComplete(_)) {
            if let Some(reply_loss) = self.open_reply_loss_for(handle).await {
                if reply_loss.claim().await {
                    return Err(AdapterError::Unavailable("runtime open reply lost".into()));
                }
            }
        }
        self.remember_attachment_receipts(handle, provenance, &receipt)
            .await;
        if let Some((key, stamp)) = close_target {
            self.close_link_at(key, stamp).await;
        }
        Ok(receipt)
    }

    async fn remember_attachment_receipts(
        &self,
        handle: &RuntimeHandle,
        provenance: &crate::wire::v4::MutationProvenance,
        receipt: &HostedMutationReceipt,
    ) {
        use crate::wire::v4::AgentReopenOutcome;

        let mut state = self.state.lock().await;
        let mut record =
            |slot: &AgentSlot, conversation: &crate::ConversationId, rt_op_id: &str, fence| {
                let key = (handle.clone(), slot.clone());
                let origin = provenance.originating_fence;
                let previous = state.attachment_receipts.get(&key);
                if previous.is_some_and(|entry| entry.originating_fence > origin) {
                    return;
                }
                let stream = previous
                    .filter(|entry| &entry.identity.conversation_id == conversation)
                    .map_or_else(Default::default, |entry| entry.stream.clone());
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
            ),
            HostedMutationReceipt::Restart(reply) => record(
                &reply.receipt.reopened.agent_id,
                &reply.receipt.reopened.conversation_id,
                &reply.receipt.rt_op_id,
                reply.authority_fence,
            ),
            HostedMutationReceipt::RestoreAndReopen(reply) => {
                for outcome in &reply.receipt.agents {
                    if let AgentReopenOutcome::Reopened(agent) = outcome {
                        record(
                            &agent.agent_id,
                            &agent.conversation_id,
                            &reply.receipt.rt_op_id,
                            reply.authority_fence,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    async fn mutation_receipt(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
        provenance: &crate::wire::v4::MutationProvenance,
    ) -> crate::Result<HostedMutationReceipt> {
        if let Some(router) = &self.owner_router {
            if let Some(request) = mutation.control_request() {
                if let Some(response) = router.route_v4(handle, &request).await {
                    let receipt = HostedMutationReceipt::from(response?);
                    control_correlation::validate_mutation(mutation, &receipt)?;
                    return Ok(receipt);
                }
            }
        }
        if self.binding(handle).await?.sandbox_id != provenance.runtime.sandbox_id {
            return Err(AdapterError::Rejected(
                "runtime mutation target differs from the bound sandbox".into(),
            ));
        }
        let endpoint = self.endpoint(handle).await?;
        let slot = mutation.slot();
        let authority = crate::owner_protocol::current_authority();
        let receiver = match (slot, authority.as_ref()) {
            (Some(slot), Some(authority)) if authority.owner().agent_id == slot.as_str() => {
                self.receiver_lease(&endpoint).await?
            }
            (_, None) => None,
            _ => return Err(AdapterError::AccessRevoked),
        };
        let url = endpoint.v4_mutation(mutation)?;
        let body = mutation.encode()?;
        let (status, bytes) = self
            .exchange_on_receiver(
                &endpoint,
                receiver.as_ref(),
                authority.as_ref().and(slot),
                || self.mutation_http(&endpoint, url, body, mutation),
            )
            .await?;
        decode_mutation(&endpoint, mutation, status, &bytes)
    }

    async fn mutation_http(
        &self,
        endpoint: &RuntimeEndpoint,
        url: url::Url,
        body: Vec<u8>,
        mutation: &HostedMutation,
    ) -> crate::Result<(http::StatusCode, Vec<u8>)> {
        use super::super::provider_http::{
            bounded_body, CONTROL_RESPONSE_BYTES, MUTATION_REFUSAL_BYTES,
        };
        let (lane, class) = match mutation {
            HostedMutation::Stop(_) | HostedMutation::PurgeSlot(_)
                if self.native_close_agent_lane
                    && crate::owner_protocol::current_authority().is_some() =>
            {
                (
                    native_pool::NativeHttpLane::CloseAgent,
                    RuntimeWorkloadClass::Control,
                )
            }
            HostedMutation::Stop(_) | HostedMutation::PurgeSlot(_) => (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Control,
            ),
            HostedMutation::Restart(_) | HostedMutation::RestoreAndReopen(_) => (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Continuity,
            ),
            _ => (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Ordinary,
            ),
        };
        let exchange = async {
            if endpoint.native_binding().is_some() {
                let endpoint = endpoint.clone().for_mutation();
                let reply = self
                    .native_http_for(
                        &endpoint,
                        http::Method::POST,
                        url,
                        body,
                        CONTROL_RESPONSE_BYTES,
                        (lane, class),
                    )
                    .await?;
                let status = reply.status;
                return Ok((status, reply.recycle().await?));
            }

            let _permit = self
                .runtime_capacity
                .acquire_request(class.effective())
                .await?;
            self.check_direct_mutation_receiver(endpoint).await?;
            let (name, token) = self.auth_header(endpoint);
            let mut token = http::HeaderValue::from_str(token)
                .map_err(|_| AdapterError::Rejected("runtime token is invalid".into()))?;
            token.set_sensitive(true);
            let mut request = self
                .http
                .post(url)
                .header(name, token)
                .header(http::header::CONTENT_TYPE, "application/json")
                .body(body);
            if let Some(owner) = crate::owner_protocol::current_header()? {
                request = request.header(crate::owner_protocol::OWNER_HEADER, owner);
            }
            let response = request.send().await.map_err(|_| {
                AdapterError::Unavailable("runtime mutation transport failed".into())
            })?;
            let status = response.status();
            let bytes = if status.is_success() {
                bounded_body(response, CONTROL_RESPONSE_BYTES).await?
            } else {
                bounded_body(response, MUTATION_REFUSAL_BYTES).await?
            };
            self.check_direct_mutation_receiver(endpoint).await?;
            Ok((status, bytes))
        };
        tokio::time::timeout(CONTROL_DEADLINE, exchange)
            .await
            .map_err(|_| AdapterError::Unavailable("runtime mutation timed out".into()))?
    }

    pub(super) async fn check_direct_mutation_receiver(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> crate::Result<()> {
        let (NativeRuntimeTransport::Direct, RuntimeDiscovery::AgentSandbox(client)) =
            (self.native_transport, &self.client)
        else {
            return Ok(());
        };
        let (handle, expected) = endpoint
            .retirement_receiver()
            .ok_or(AdapterError::AccessRevoked)?;
        let current = client.pod_binding(&handle).await?;
        let receiver = crate::RetirementPod::try_from(&current).ok();
        let address = std::net::SocketAddr::new(current.pod_ip, SUPERVISOR_PORT);
        let url = endpoint.control()?;
        if receiver.as_ref() != Some(&expected)
            || url.socket_addrs(|| None).ok().as_deref() != Some(&[address])
            || endpoint.control_token()
                != Some(client.control_token(&current.sandbox_name).as_str())
        {
            return Err(AdapterError::AccessRevoked);
        }
        Ok(())
    }
}

fn decode_mutation(
    endpoint: &RuntimeEndpoint,
    request: &HostedMutation,
    status: http::StatusCode,
    bytes: &[u8],
) -> crate::Result<HostedMutationReceipt> {
    use super::super::provider_http::decode_mutation_failure;
    use super::control::guarded_close_telemetry::decode_guarded_mutation;
    use crate::wire::v4::{ControlResponse, MutationRefusal};
    let (fence, operation_id, _) = request.authority();
    if let Some(failure) = decode_mutation_failure(
        status,
        bytes,
        matches!(request, HostedMutation::InstallSkill(_)),
    ) {
        return Err(failure);
    }

    // Tagged companion replies contain the same fenced receipt in their data
    // field. Decode the tag strictly before using the shared guarded decoder.
    macro_rules! guarded {
        ($name:literal, $variant:ident, $payload:path, $bytes:expr) => {{
            let result = decode_guarded_mutation::<$payload>(
                endpoint,
                $name,
                operation_id,
                fence,
                status,
                $bytes,
                |receipt| {
                    control_correlation::validate_mutation(
                        request,
                        &HostedMutationReceipt::$variant(FencedReceipt::new(
                            fence,
                            receipt.clone(),
                        )),
                    )
                },
            )?;
            match result {
                Ok(receipt) => Ok(HostedMutationReceipt::$variant(receipt)),
                Err(MutationRefusal::StaleFence { current_fence }) => {
                    Err(AdapterError::StaleFence { current_fence })
                }
            }
        }};
    }

    macro_rules! companion {
        ($name:literal, $tag:ident, $variant:ident, $payload:path) => {{
            let data = if status.is_success() {
                let parsed: ControlResponse = serde_json::from_slice(bytes)
                    .map_err(|_| AdapterError::Rejected("invalid tagged runtime reply".into()))?;
                let ControlResponse::$tag(receipt) = parsed else {
                    return Err(AdapterError::Rejected(
                        "runtime returned another control operation".into(),
                    ));
                };
                serde_json::to_vec(&receipt)
                    .map_err(|_| AdapterError::Rejected("invalid tagged runtime receipt".into()))?
            } else {
                Vec::new()
            };
            let inner = if status.is_success() {
                data.as_slice()
            } else {
                bytes
            };
            guarded!($name, $variant, $payload, inner)
        }};
    }

    use crate::wire::v4;
    match request {
        HostedMutation::Bootstrap(_) => {
            guarded!("bootstrap", Bootstrap, v4::BootstrapRuntimeReceipt, bytes)
        }
        HostedMutation::InitializeWorkspace(_) => guarded!(
            "initialize_workspace",
            InitializeWorkspace,
            v4::InitializeWorkspaceReceipt,
            bytes
        ),
        HostedMutation::RemoveWorkspace(_) => guarded!(
            "remove_workspace",
            RemoveWorkspace,
            v4::RemoveWorkspaceReceipt,
            bytes
        ),
        HostedMutation::OpenComplete(_) => guarded!(
            "open_agent_complete",
            OpenComplete,
            v4::OpenAgentCompleteReceipt,
            bytes
        ),
        HostedMutation::PurgeSlot(_) => guarded!(
            "purge_agent_slot",
            PurgeSlot,
            v4::PurgeAgentSlotReceipt,
            bytes
        ),
        HostedMutation::RestoreAndReopen(_) => guarded!(
            "restore_and_reopen_batch",
            RestoreAndReopen,
            v4::RestoreAndReopenBatchReceipt,
            bytes
        ),
        HostedMutation::PrepareResources(_) => companion!(
            "prepare_agent_resources",
            PrepareAgentResources,
            PrepareResources,
            v4::PrepareAgentResourcesReceipt
        ),
        HostedMutation::Restart(_) => companion!(
            "restart_agent",
            RestartAgent,
            Restart,
            v4::RestartAgentReceipt
        ),
        HostedMutation::Stop(_) => companion!("stop_agent", StopAgent, Stop, v4::StopAgentReceipt),
        HostedMutation::InstallSkill(_) => companion!(
            "install_skill",
            InstallSkill,
            InstallSkill,
            v4::InstallSkillReceipt
        ),
        HostedMutation::RotateCredential(_) => companion!(
            "rotate_credential",
            RotateCredential,
            RotateCredential,
            v4::RotateCredentialReceipt
        ),
    }
}

#[cfg(test)]
pub(super) fn open_fixture() -> (
    crate::wire::v4::OpenAgentCompleteRequest,
    crate::wire::v4::OpenAgentCompleteResponse,
) {
    use crate::wire::v4::*;
    let base = "b".repeat(40);
    let rt_op_id = "a".repeat(64);
    let agent_id = AgentSlot::new("agent-1");
    let request = crate::wire::FencedRequest::new_v4(
        7,
        OpenAgentCompletePayload {
            rt_op_id: rt_op_id.clone(),
            resources: AgentResourcePlan {
                agent_id: agent_id.clone(),
                worktree: WorktreeTarget {
                    workspace: "workspace".into(),
                    name: "worktree".into(),
                },
                base: base.clone(),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            launch: AgentProcessPlan {
                program: "fixture-acp".into(),
                args: vec![],
                env: BTreeMap::new(),
            },
        },
        MutationProvenance {
            originating_fence: 7,
            runtime: RuntimeIdentity {
                sandbox_id: "logical-sandbox".into(),
                generation: 1,
                home_identity: "fixture-home".into(),
                boot_id: "c".repeat(32),
            },
            workspace_id: Some("logical-workspace".into()),
        },
    );
    let response = FencedReceipt::new(
        7,
        OpenAgentCompleteReceipt {
            rt_op_id,
            resources: PreparedAgentResources {
                agent_id,
                worktree_path: "/home/workspace/.worktrees/worktree".into(),
                branch: "cma/worktree".into(),
                base_commit: base,
                home: "/home/.cma/agents/agent-1/home".into(),
            },
            conversation_id: crate::ConversationId::new("conversation-1"),
        },
    );
    (request, response)
}

#[cfg(test)]
pub(super) fn attachment_settings() -> HostedAgentOpenSettings {
    HostedAgentOpenSettings {
        coordinated_ingress: false,
        retained_json: false,
        bounded_raw_output: false,
        bounded_permission_state: false,
        output_json_budget: false,
        shared_runtime_output: false,
        already_initialized_error: None,
        open_completion: None,
        context_refresh: None,
        permission_mode: None,
        own_credential: false,
        channel_tool: None,
        provider_tool: None,
        access_tool: None,
        recovered_prompt: None,
        recovered_context_sequence: None,
    }
}

#[cfg(test)]
pub(super) fn fixture_ready_boundary(stream: uuid::Uuid) -> serde_json::Value {
    serde_json::json!({
        "boundary": {
            "stream_id": stream,
            "acknowledged_through": 0,
            "first_retained": 1,
            "observed_through": 0,
        }
    })
}

#[cfg(test)]
pub(super) fn fixture_attachment_query(operation: &str) -> String {
    format!(
        "bootId={}&rtOpId={operation}&conversationId=conversation-1&outputAck=1",
        "c".repeat(32)
    )
}

#[cfg(test)]
pub(super) async fn serve_retained_open(
    listener: &tokio::net::TcpListener,
    token: &str,
    receipt: &crate::wire::v4::OpenAgentCompleteReceipt,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    use futures_util::{SinkExt as _, StreamExt as _};
    use serde_json::json;
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response},
        Message,
    };

    let (stream, _) = listener.accept().await.unwrap();
    let mut socket =
        tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
            assert_eq!(request.uri().path(), "/runtime/agents/agent-1/conversation");
            assert_eq!(
                request.uri().query(),
                Some(fixture_attachment_query(&receipt.rt_op_id).as_str())
            );
            assert_eq!(request.headers()["x-cma-runtime-token"], token);
            Ok(response)
        })
        .await
        .unwrap();
    let stream_id = uuid::Uuid::from_u128(1);
    socket
        .send(Message::Text(
            json!({
                "t": "ready", "wireVersion": 1, "lanes": ["ctl", "conv"], "agentId": "agent-1",
                "outputAcknowledgement": { "version": 1, "streamId": stream_id },
                "reattachedOutput": fixture_ready_boundary(stream_id),
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let frame = |cursor: u64, value: serde_json::Value| {
        let mut bytes = vec![0x04];
        bytes.extend_from_slice(stream_id.as_bytes());
        bytes.extend_from_slice(&cursor.to_be_bytes());
        bytes.extend(serde_json::to_vec(&value).unwrap());
        Message::Binary(bytes)
    };
    for (cursor, method) in [(1, "initialize"), (2, "session/load")] {
        let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
            panic!("expected conversation RPC");
        };
        assert_eq!(bytes[0], crate::hosted::acp::LANE_CONVERSATION);
        let call: serde_json::Value = serde_json::from_slice(&bytes[1..]).unwrap();
        assert_eq!(call["method"], method);
        if method == "session/load" {
            assert_eq!(
                call["params"]["sessionId"].as_str(),
                Some(receipt.conversation_id.0.as_ref())
            );
            assert_eq!(call["params"]["cwd"], receipt.resources.worktree_path);
        }
        socket
            .send(frame(
                cursor,
                json!({"jsonrpc": "2.0", "id": call["id"], "result": {}}),
            ))
            .await
            .unwrap();
    }
    socket
        .send(frame(
            3,
            json!({
                "jsonrpc": "2.0", "method": "session/update", "params": {
                    "sessionId": receipt.conversation_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "retained" }
                    }
                }
            }),
        ))
        .await
        .unwrap();
    for cursor in 1u64..=3 {
        let Message::Binary(ack) = socket.next().await.unwrap().unwrap() else {
            panic!("expected output acknowledgement");
        };
        assert_eq!(ack.len(), 25);
        assert_eq!(ack[0], 0x05);
        assert_eq!(&ack[1..17], stream_id.as_bytes());
        assert_eq!(&ack[17..], &cursor.to_be_bytes());
    }
    socket
}
