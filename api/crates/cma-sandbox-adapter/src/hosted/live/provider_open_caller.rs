//! Route fenced mutations through the selected authenticated runtime.
use super::*;
use crate::agent_sandbox::native::RuntimeWorkloadScope;
use crate::hosted::live::{HostedMutation, HostedMutationReceipt};
#[cfg(test)]
use crate::wire::FencedReceipt;
use crate::hosted_provider_open::{self, OpenReplyRefusal, OpenRequestRefusal};
use crate::hosted_provider_open_policy::{
    forget_unadmitted_open, open_agent_receiver, open_close_lane_probe, open_direct_receiver_check,
    open_native_lane, open_owner_route, open_owner_router, open_response_limit,
    open_uses_sandbox_owner, AgentReceiverRoute, DirectReceiverCheck, OpenOwnerRoute,
};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "provider_open_notice_bridge.rs"]
mod notice;

impl ProviderHostedControlTransport {
    // formal: blocked — Dispatch the original fenced mutation and retain its actual attachment receipts. | Tokio transport, Wire receipt and atomic observation | Apply the checked input and dispatch refusal rules before preserving the original correlation and closure order. | hosted::live::provider_transport::tests::retirement::local_attachment_refusals_release_history_for_fresh_origin
    pub(in crate::hosted::live) async fn mutate(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
    ) -> crate::Result<HostedMutationReceipt> {
        let (fence, operation_id, provenance) = hosted_provider_open::validate_mutation_input(
            mutation,
        )
        .map_err(|error| match error {
            OpenRequestRefusal::Provenance => {
                AdapterError::Rejected("runtime mutation provenance is missing or invalid".into())
            }
            OpenRequestRefusal::OperationId => {
                AdapterError::Rejected("runtime mutation operation ID is invalid".into())
            }
        })?;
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
                let stale_fence = match &error {
                    AdapterError::StaleFence { current_fence } => Some(*current_fence),
                    _ => None,
                };
                if forget_unadmitted_open(
                    dispatch_started.load(Ordering::Relaxed),
                    stale_fence,
                    fence,
                ) {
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

    // formal: blocked — Choose the exact owner and receiver before sending the original request. | Owner routing and provider transport | Apply the checked Sandbox owner, agent receiver and mutation binding routes before dispatch. | hosted::live::provider_transport::tests::attachment_order::registration::restart_purges_its_own_opening_but_foreign_fault_cannot_cancel_ready
    async fn mutation_receipt(
        &self,
        handle: &RuntimeHandle,
        mutation: &HostedMutation,
        provenance: &crate::wire::v4::MutationProvenance,
        dispatch_started: &AtomicBool,
    ) -> crate::Result<HostedMutationReceipt> {
        let slot = mutation.slot();
        let sandbox_owner = if open_uses_sandbox_owner(slot.is_some(), mutation.route()) {
            super::super::sandbox_owner::sandbox_owner_header(handle, &provenance.runtime)?
        } else {
            None
        };
        if let Some(router) = open_owner_router(sandbox_owner.is_some(), self.owner_router.as_ref())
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
        if !crate::sandbox_owner_policy::sandbox_owner_scope_matches(
            &provenance.runtime.sandbox_id,
            Some(&self.binding(handle).await?.sandbox_id),
        ) {
            return Err(AdapterError::Rejected(
                "runtime mutation target differs from the bound sandbox".into(),
            ));
        }
        let endpoint = self.endpoint(handle).await?;
        let authority = crate::owner_protocol::current_authority();
        let endpoint = match open_owner_route(sandbox_owner, authority.is_some()) {
            OpenOwnerRoute::Sandbox(header) => endpoint.with_sandbox_owner(header),
            OpenOwnerRoute::Unscoped => endpoint,
            OpenOwnerRoute::Refuse => return Err(AdapterError::AccessRevoked),
        };
        let owner = authority
            .as_ref()
            .and_then(|authority| slot.map(|_| authority.owner()));
        let receiver = match open_agent_receiver(
            slot.map(|slot| slot.as_str()),
            owner.as_ref().map(|owner| owner.agent_id.as_str()),
            authority.is_some(),
        ) {
            AgentReceiverRoute::Lease => self.acquire_receiver_lease(&endpoint, None).await?,
            AgentReceiverRoute::Unscoped => None,
            AgentReceiverRoute::Refuse => return Err(AdapterError::AccessRevoked),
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
                    crate::runtime_request_audit::record_mutation_attempt(mutation, provenance);
                    self.mutation_http(&endpoint, url, body, Some(mutation))
                },
            )
            .await?;
        let receipt = decode_mutation(&endpoint, mutation, status, &bytes)?;
        self.park_receiver_lease(Some(handle), &endpoint, receiver)
            .await;
        Ok(receipt)
    }

    // formal: blocked — Send through the original native or direct request lane and deadline. | reqwest, Tokio time and native transport | Apply exact lane and body-limit rules to the original mutation before dispatch. | hosted::live::provider_transport::tests::retirement::retained_opensandbox_refuses_an_uncorrelated_reopen_acknowledgement
    async fn mutation_http(
        &self,
        endpoint: &RuntimeEndpoint,
        url: url::Url,
        body: Vec<u8>,
        mutation: Option<&HostedMutation>,
    ) -> crate::Result<(http::StatusCode, Vec<u8>)> {
        use super::super::provider_http::{bounded_body, MUTATION_REFUSAL_BYTES};
        let response_limit = open_response_limit(mutation.is_some());
        let route = mutation.map(HostedMutation::route);
        let authority = if open_close_lane_probe(route, self.native_close_agent_lane) {
            crate::owner_protocol::current_authority().is_some()
        } else {
            false
        };
        let (lane, class) = open_native_lane(route, self.native_close_agent_lane, authority);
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

    // formal: blocked — Recheck the actual direct receiver, address and token before and after sending. | Kubernetes Pod read and URL socket lookup | Apply the checked staged receiver route, observing address and token only when requested. | hosted::live::provider_endpoint::tests::native_receiver_prefers_converted_binding_and_preserves_direct_fallback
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
        let receiver_matches = receiver.as_ref() == Some(&expected);
        if open_direct_receiver_check(receiver_matches, None, None)
            != DirectReceiverCheck::CheckAddress
        {
            return Err(AdapterError::AccessRevoked);
        }
        let address_matches = url.socket_addrs(|| None).ok().as_deref() == Some(&[address]);
        if open_direct_receiver_check(receiver_matches, Some(address_matches), None)
            != DirectReceiverCheck::CheckToken
        {
            return Err(AdapterError::AccessRevoked);
        }
        let token_matches =
            endpoint.control_token() == Some(client.control_token(&current.sandbox_name).as_str());
        if open_direct_receiver_check(receiver_matches, Some(address_matches), Some(token_matches))
            != DirectReceiverCheck::Accept
        {
            return Err(AdapterError::AccessRevoked);
        }
        Ok(())
    }
}

// formal: blocked — Decode the original guarded reply and preserve the Layer 3 correlation error. | Wire response and adapter receipt decoder | Apply the prior failure classification before the lower tagged and guarded receipt decoder. | hosted::live::provider_endpoint::tests::v4_wire::open_agent_complete
fn decode_mutation(
    endpoint: &RuntimeEndpoint,
    request: &HostedMutation,
    status: http::StatusCode,
    bytes: &[u8],
) -> crate::Result<HostedMutationReceipt> {
    use super::super::provider_http::{checkout_refusal_code, decode_mutation_failure};
    if let Some(failure) = decode_mutation_failure(
        status,
        bytes,
        matches!(request, HostedMutation::InstallSkill(_)),
        checkout_refusal_code(request),
    ) {
        return Err(failure);
    }
    hosted_provider_open::decode_guarded_open_reply(
        request,
        status,
        bytes,
        endpoint
            .native_identity()
            .and_then(|identity| identity.sandbox_id.as_deref()),
        endpoint
            .native_binding()
            .map(|(_, pod)| pod.pod_uid.as_str()),
        |receipt| control_correlation::validate_mutation(request, receipt),
    )
    .map_err(|error| match error {
        OpenReplyRefusal::InvalidTaggedReply => {
            AdapterError::Rejected("invalid tagged runtime reply".into())
        }
        OpenReplyRefusal::WrongOperation => {
            AdapterError::Rejected("runtime returned another control operation".into())
        }
        OpenReplyRefusal::InvalidTaggedReceipt => {
            AdapterError::Rejected("invalid tagged runtime receipt".into())
        }
        OpenReplyRefusal::InvalidGuarded => {
            AdapterError::Rejected("invalid guarded runtime response".into())
        }
        OpenReplyRefusal::Unavailable(status) => {
            AdapterError::Unavailable(format!("guarded runtime request returned {status}"))
        }
        OpenReplyRefusal::StaleFence(current_fence) => AdapterError::StaleFence { current_fence },
        OpenReplyRefusal::WorkspaceDiscarded(Some(evidence)) => {
            AdapterError::InitializeWorkspaceDiscarded(evidence)
        }
        OpenReplyRefusal::WorkspaceDiscarded(None) => {
            AdapterError::Rejected("runtime returned invalid Workspace discard evidence".into())
        }
        OpenReplyRefusal::Correlation(error) => error,
    })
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
