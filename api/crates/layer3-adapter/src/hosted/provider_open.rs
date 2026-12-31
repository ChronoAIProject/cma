//! Route fenced mutations through the selected authenticated runtime.
use super::*;
use crate::hosted::{HostedMutation, HostedMutationReceipt};
use crate::wire::FencedReceipt;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "provider_open/notice.rs"]
mod notice;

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
            HostedMutation::Stop(_) => {
                let key = (handle.clone(), slot.expect("slot-scoped mutation").clone());
                self.mutation_close_stamp(&key, provenance.originating_fence)
                    .await
                    .map(|stamp| (key, stamp))
            }
            _ => None,
        };
        let attachment = self
            .attachment_mutation(handle, mutation, provenance, operation_id)
            .await?;
        let dispatch_started = AtomicBool::new(false);
        let receipt = match self
            .mutation_receipt(handle, mutation, provenance, &dispatch_started)
            .await
        {
            Ok(receipt) => receipt,
            Err(error) => {
                if !dispatch_started.load(Ordering::Relaxed)
                    || matches!(error, AdapterError::StaleFence { current_fence } if current_fence > fence)
                {
                    self.forget_unadmitted_attachment(handle, &attachment).await;
                }
                return Err(error);
            }
        };
        control_correlation::validate_mutation_home(handle, mutation, &receipt)?;
        if matches!(mutation, HostedMutation::OpenComplete(_)) {
            if let Some(reply_loss) = self.open_reply_loss_for(handle).await {
                if reply_loss.claim().await {
                    return Err(AdapterError::Unavailable("runtime open reply lost".into()));
                }
            }
        }
        self.remember_attachment_receipts(handle, provenance, attachment, &receipt)
            .await?;
        if let Some((key, stamp)) = close_target {
            self.close_link_at(key, stamp).await;
        }
        Ok(receipt)
    }

    async fn mutation_receipt(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
        provenance: &crate::wire::v4::MutationProvenance,
        dispatch_started: &AtomicBool,
    ) -> crate::Result<HostedMutationReceipt> {
        let slot = mutation.slot();
        let sandbox_owner = match (slot, mutation) {
            (None, _) | (_, HostedMutation::PrepareResources(_)) => {
                super::super::sandbox_owner::sandbox_owner_header(handle, &provenance.runtime)?
            }
            _ => None,
        };
        if let Some(router) = self
            .owner_router
            .as_ref()
            .filter(|_| sandbox_owner.is_none())
        {
            if let Some(request) = mutation.control_request() {
                dispatch_started.store(true, Ordering::Relaxed);
                if let Some(response) = router.route_v4(handle, &request).await {
                    let receipt = HostedMutationReceipt::from(response?);
                    control_correlation::validate_mutation(mutation, &receipt)?;
                    return Ok(receipt);
                }
                dispatch_started.store(false, Ordering::Relaxed);
            }
        }
        if self.binding(handle).await?.sandbox_id != provenance.runtime.sandbox_id {
            return Err(AdapterError::Rejected(
                "runtime mutation target differs from the bound sandbox".into(),
            ));
        }
        let endpoint = self.endpoint(handle).await?;
        let authority = crate::owner_protocol::current_authority();
        let endpoint = match (sandbox_owner, authority.as_ref()) {
            (Some(header), None) => endpoint.with_sandbox_owner(header),
            (None, _) => endpoint,
            (Some(_), Some(_)) => return Err(AdapterError::AccessRevoked),
        };
        let receiver = match (slot, authority.as_ref()) {
            (Some(slot), Some(authority)) if authority.owner().agent_id == slot.as_str() => {
                self.acquire_receiver_lease(&endpoint, None).await?
            }
            (_, None) => None,
            _ => return Err(AdapterError::AccessRevoked),
        };
        let url = endpoint.v4_mutation(mutation)?;
        let body = mutation.encode()?;
        let (status, bytes) = self
            .exchange_on_receiver(
                &endpoint,
                receiver.as_ref().map(ownership::AcquiredLease::as_lease),
                authority.as_ref().and(slot),
                || {
                    dispatch_started.store(true, Ordering::Relaxed);
                    let removal = match mutation {
                        HostedMutation::RemoveWorkspace(remove) => Some((
                            remove.request.workspace_id.as_str(),
                            remove.request.rt_op_id.as_str(),
                        )),
                        _ => None,
                    };
                    cma_sandbox_contract::runtime_request_audit::record_mutation_attempt(
                        removal,
                        provenance.runtime.sandbox_id.as_str(),
                    );
                    self.mutation_http(&endpoint, url, body, Some(mutation))
                },
            )
            .await?;
        let receipt = decode_mutation(&endpoint, mutation, status, &bytes)?;
        self.park_receiver_lease(Some(handle), &endpoint, receiver)
            .await;
        Ok(receipt)
    }

    async fn mutation_http(
        &self,
        endpoint: &RuntimeEndpoint,
        url: url::Url,
        body: Vec<u8>,
        mutation: Option<&HostedMutation>,
    ) -> crate::Result<(http::StatusCode, Vec<u8>)> {
        use super::super::provider_http::{
            bounded_body, CONTROL_RESPONSE_BYTES, MUTATION_REFUSAL_BYTES,
        };
        let response_limit = mutation.map_or(32 * 1024, |_| CONTROL_RESPONSE_BYTES);
        let (lane, class) = match mutation {
            Some(HostedMutation::Stop(_) | HostedMutation::PurgeSlot(_))
                if self.native_close_agent_lane
                    && crate::owner_protocol::current_authority().is_some() =>
            {
                (
                    native_pool::NativeHttpLane::CloseAgent,
                    RuntimeWorkloadClass::Control,
                )
            }
            Some(HostedMutation::Stop(_) | HostedMutation::PurgeSlot(_)) => (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Control,
            ),
            Some(HostedMutation::Restart(_) | HostedMutation::RestoreAndReopen(_)) => (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Continuity,
            ),
            // Open holds the control connection until authentication finishes.
            // Its short, owner-fenced observation must use a different connection.
            None => (
                native_pool::NativeHttpLane::Ownership,
                RuntimeWorkloadClass::Control,
            ),
            _ => (
                native_pool::NativeHttpLane::Control,
                RuntimeWorkloadClass::Ordinary,
            ),
        };
        let exchange = async {
            if endpoint.native_binding().is_some() {
                let endpoint = endpoint.clone().for_mutation(mutation);
                let mut body = body;
                if matches!(mutation, Some(HostedMutation::RestoreAndReopen(_))) {
                    if let Some(reply) = ownership::send_prepared_revive_reopen(
                        self,
                        &endpoint,
                        &url,
                        &mut body,
                        response_limit,
                    )
                    .await?
                    {
                        return Ok(reply);
                    }
                }
                let open = matches!(mutation, Some(HostedMutation::OpenComplete(_)));
                return self
                    .native_mutation_http(&endpoint, url, body, response_limit, (lane, class), open)
                    .await;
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
            if let Some((name, owner)) = endpoint.sandbox_owner() {
                request = request.header(name, owner);
            } else if let Some(owner) = crate::owner_protocol::current_header()? {
                request = request.header(crate::owner_protocol::OWNER_HEADER, owner);
            }
            let response = request.send().await.map_err(|_| {
                AdapterError::Unavailable("runtime mutation transport failed".into())
            })?;
            let status = response.status();
            let bytes = if status.is_success() {
                bounded_body(response, response_limit).await?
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
    use super::super::provider_http::{checkout_refusal_code, decode_mutation_failure};
    use super::control::guarded_close_telemetry::decode_guarded_mutation;
    use crate::wire::v4::{ControlResponse, MutationRefusal};
    let (fence, operation_id, _) = request.authority();
    if let Some(failure) = decode_mutation_failure(
        status,
        bytes,
        matches!(request, HostedMutation::InstallSkill(_)),
        checkout_refusal_code(request),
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
        HostedMutation::BootstrapPrepared(_) => guarded!(
            "bootstrap_prepared_runtime",
            BootstrapPrepared,
            v4::BootstrapPreparedRuntimeReceipt,
            bytes
        ),
        HostedMutation::InitializeWorkspace(initialize) => {
            if status == v4::INITIALIZE_WORKSPACE_DISCARDED_STATUS {
                return Err(super::super::provider_http::decode_workspace_discard(
                    initialize, bytes,
                ));
            }
            guarded!(
                "initialize_workspace",
                InitializeWorkspace,
                v4::InitializeWorkspaceReceipt,
                bytes
            )
        }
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
    let branch = format!("cma/worktree-{rt_op_id}");
    let response = FencedReceipt::new(
        7,
        OpenAgentCompleteReceipt {
            rt_op_id,
            resources: PreparedAgentResources {
                agent_id,
                worktree_path: "/home/workspace/.worktrees/worktree".into(),
                branch,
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
        retained_permission: None,
        own_credential: false,
        channel_tool: None,
        provider_tool: None,
        access_tool: None,
        recovered_prompt: None,
        recovered_context_sequence: None,
    }
}

#[cfg(test)]
pub(super) use super::super::provider_http::{
    fixture_attachment_query, fixture_ready_boundary, serve_retained_open,
};
