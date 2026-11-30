use super::*;
use crate::{RetirementPod, RetirementReceiverProbe};

#[path = "provider_control/guarded_close_telemetry.rs"]
pub(super) mod guarded_close_telemetry;

impl ProviderHostedControlTransport {
    pub(super) async fn probe_owned_retirement_receiver(
        &self,
        handle: &RuntimeHandle,
        request: &crate::provider::ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        owner: &crate::owner_protocol::TransportOwner,
        expected_uid: Option<&str>,
    ) -> crate::Result<RetirementReceiverProbe> {
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Ok(RetirementReceiverProbe::Inconclusive);
        };
        owner.validate()?;
        let first = client.retirement_probe_pod(handle, request, home).await?;
        if expected_uid.is_some_and(|uid| uid != first.0) {
            return Err(AdapterError::Rejected(
                "retirement receiver UID changed".into(),
            ));
        }
        let mut current = first.clone();
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                current = client.retirement_probe_pod(handle, request, home).await?;
                if current.0 != first.0 {
                    return Err(AdapterError::Rejected(
                        "retirement receiver UID changed".into(),
                    ));
                }
            }
            let unreachable = if let Some(binding) = &current.1 {
                match self
                    .challenge_native_receiver_with_policy(handle, binding, owner, true)
                    .await
                {
                    Err(error @ AdapterError::Unavailable(_))
                        if self.native_transport != NativeRuntimeTransport::Direct =>
                    {
                        if !client.retirement_loopback_unavailable(binding).await? {
                            return Err(error);
                        }
                        true
                    }
                    result => result?,
                }
            } else {
                true
            };
            if client.retirement_probe_pod(handle, request, home).await? != current {
                return Err(AdapterError::Rejected(
                    "retirement receiver changed during probe".into(),
                ));
            }
            if !unreachable {
                return Ok(RetirementReceiverProbe::Reachable(RetirementPod::by_uid(
                    current.0,
                )));
            }
        }
        Ok(RetirementReceiverProbe::Unreachable(RetirementPod::by_uid(
            first.0,
        )))
    }

    /// Read the negotiated policy on the same native Pod and boot that supplied
    /// the ordinary runtime status. A valid legacy reply supplies no policy.
    pub async fn observe_native_startup_policy(
        &self,
        handle: &RuntimeHandle,
        pod: &crate::agent_sandbox::PodBinding,
        request: &crate::RuntimeStatusRequest,
        boot_id: &str,
    ) -> crate::Result<Option<crate::RuntimeStartupPolicyObservation>> {
        request.validate()?;
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Err(AdapterError::Unsupported(
                "startup policy requires a native Sandbox".into(),
            ));
        };
        let endpoint = self
            .endpoint(handle)
            .await?
            .with_accept(crate::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE);
        let Some((_, endpoint_pod)) = endpoint.native_binding() else {
            return Err(AdapterError::Unsupported(
                "startup policy requires a fenced native control stream".into(),
            ));
        };
        if endpoint_pod != pod
            || pod
                .runtime_container_id
                .as_deref()
                .is_none_or(str::is_empty)
            || endpoint
                .native_identity()
                .and_then(|identity| identity.sandbox_id.as_deref())
                != Some(request.sandbox_id.as_str())
        {
            return Err(AdapterError::Rejected(
                "startup policy target differs from the observed runtime container".into(),
            ));
        }
        let exchange = async {
            let receiver = self.receiver_lease(&endpoint).await?;
            if let Some(receiver) = &receiver {
                receiver.check_control(self, &endpoint, None).await?;
            }
            let frame = RequestFrame::RuntimeStatus(request.clone());
            let body = serde_json::to_vec(&frame).map_err(|_| {
                AdapterError::Rejected("runtime status request could not be encoded".into())
            })?;
            let response = self
                .native_http(
                    &endpoint,
                    http::Method::POST,
                    endpoint.control()?,
                    body,
                    crate::runtime_startup_policy::MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES,
                )
                .await?;
            if !response.status.is_success() {
                return Err(AdapterError::Unavailable(
                    "startup policy status request was refused".into(),
                ));
            }
            let policy = crate::RuntimeStartupPolicyObservation::decode(&response.bytes, request)?;
            let negotiated = response
                .content_type
                .as_ref()
                .and_then(|value| value.to_str().ok())
                == Some(crate::RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE);
            if negotiated != policy.is_some() {
                return Err(AdapterError::Rejected(
                    "startup policy status did not match its negotiated media type".into(),
                ));
            }
            if policy
                .as_ref()
                .is_some_and(|observation| observation.runtime.boot_id != boot_id)
                || client.pod_binding(handle).await? != *pod
            {
                return Err(AdapterError::Rejected(
                    "runtime container or boot changed during startup policy observation".into(),
                ));
            }
            if let Some(authority) = crate::owner_protocol::current_authority() {
                authority.check().await?;
            }
            response.recycle().await?;
            Ok(policy)
        };
        tokio::time::timeout(CONTROL_DEADLINE, exchange)
            .await
            .map_err(|_| AdapterError::Unavailable("startup policy status timed out".into()))?
    }

    pub(super) async fn verify_retained_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> crate::Result<crate::RuntimeStartupPolicyObservation> {
        let RuntimeDiscovery::AgentSandbox(client) = &self.client else {
            return Err(AdapterError::Unsupported(
                "retained startup policy requires a native Sandbox".into(),
            ));
        };
        if !readback
            .config_digest
            .strip_prefix("sha256:")
            .is_some_and(crate::hosted::reply::valid_sha256)
        {
            return Err(AdapterError::Rejected(
                "retained runtime config digest is invalid".into(),
            ));
        }
        crate::hosted::validate_runtime_image(readback.image)?;
        let pod = client.pod_binding(handle).await?;
        let incarnation = client.receiver_incarnation(handle, &pod).await?;
        if !incarnation.matches_retained_startup_policy(readback) {
            return Err(AdapterError::Unavailable(
                "admitted runtime image is not observed".into(),
            ));
        }
        let observed = self
            .observe_native_startup_policy(handle, &pod, readback.runtime, readback.boot_id)
            .await?
            .ok_or_else(|| {
                AdapterError::Unavailable(
                    "admitted runtime startup policy is not observable".into(),
                )
            })?;
        if observed.legacy_journal_recovery_enabled != readback.journal_recovery
            || client.receiver_incarnation(handle, &pod).await? != incarnation
        {
            return Err(AdapterError::Unavailable(
                "admitted runtime startup policy evidence changed".into(),
            ));
        }
        Ok(observed)
    }

    pub fn with_native_close_agent_lane(mut self, enabled: bool) -> Self {
        self.native_close_agent_lane = enabled;
        self
    }

    pub(super) async fn control(
        &self,
        endpoint: &RuntimeEndpoint,
        request: &RequestFrame,
    ) -> crate::Result<ResponseFrame> {
        if matches!(request, RequestFrame::RuntimeStatus(_)) {
            let ownership = crate::reopen_diagnostics::measure(
                "status_receiver",
                self.receiver_lease_for_control(endpoint, request),
            )
            .await?;
            return crate::reopen_diagnostics::measure(
                "status_wire",
                self.exchange_on_receiver(endpoint, ownership.as_ref(), None, || {
                    self.control_exchange(endpoint, request)
                }),
            )
            .await;
        }
        let ownership = self.receiver_lease_for_control(endpoint, request).await?;
        self.exchange_on_receiver(endpoint, ownership.as_ref(), None, || {
            self.control_exchange(endpoint, request)
        })
        .await
    }

    pub(super) async fn control_bound_file_read(
        &self,
        endpoint: &RuntimeEndpoint,
        file: crate::AgentFileReadRequest,
    ) -> crate::Result<ResponseFrame> {
        let request = RequestFrame::ReadAgentFile(file);
        if let Some(lease) = self.live_file_receiver(endpoint).await? {
            return self
                .exchange_on_receiver(endpoint, Some(&lease), None, || {
                    self.control_exchange(endpoint, &request)
                })
                .await;
        }
        self.control(endpoint, &request).await
    }

    async fn live_file_receiver(
        &self,
        endpoint: &RuntimeEndpoint,
    ) -> crate::Result<Option<std::sync::Arc<ownership::ReceiverLease>>> {
        let (Some((handle, _)), Some(authority)) = (
            endpoint.native_binding(),
            crate::owner_protocol::current_authority(),
        ) else {
            return Ok(None);
        };
        let owner = authority.owner();
        let agent = crate::AgentSlot(owner.agent_id.clone());
        let lease = self
            .state
            .lock()
            .await
            .links
            .get(&(handle.clone(), agent))
            .filter(|link| !link.reader.is_finished() && !link.relay.is_finished())
            .and_then(|link| link._ownership.clone());
        let Some(lease) = lease else {
            return Ok(None);
        };
        if !lease.matches(self, endpoint, &authority, &owner.agent_id)? {
            return Ok(None);
        }
        Ok(Some(lease))
    }

    pub(super) async fn open_on_receiver_lease(
        &self,
        endpoint: &RuntimeEndpoint,
        launch: &FencedRequest<AgentLaunch>,
        ownership: &ownership::ReceiverLease,
    ) -> crate::Result<ResponseFrame> {
        let request = RequestFrame::OpenAgent(launch.clone());
        self.require_supported_operation(&request)?;
        tracing::debug!(
            stage = "open_receiver_lease_reuse",
            "Open reuses its live receiver lease"
        );
        crate::reopen_diagnostics::measure(
            "open_wire",
            self.exchange_on_receiver(
                endpoint,
                Some(ownership),
                Some(&launch.request.agent_id),
                || self.control_exchange(endpoint, &request),
            ),
        )
        .await
    }

    fn control_exchange<'a>(
        &'a self,
        endpoint: &'a RuntimeEndpoint,
        request: &'a RequestFrame,
    ) -> futures_util::future::BoxFuture<'a, crate::Result<ResponseFrame>> {
        // The native HTTP future is large. Sharing the exchange must not inline
        // another copy of its state into each caller's ownership/capacity scope.
        Box::pin(async move {
            let url = endpoint.control()?;
            let auth = self.auth_header(endpoint);
            let reads_status = matches!(request, RequestFrame::RuntimeStatus(_));
            let exchange = async {
                if endpoint.native_binding().is_some() {
                    let lane = if self.native_close_agent_lane
                        && matches!(request, RequestFrame::CloseAgent(_))
                        && crate::owner_protocol::current_authority().is_some()
                    {
                        native_pool::NativeHttpLane::CloseAgent
                    } else {
                        native_pool::NativeHttpLane::Control
                    };
                    let body = serde_json::to_vec(request).map_err(|_| {
                        AdapterError::Rejected("runtime request could not be encoded".into())
                    })?;
                    let reply = crate::workspace_prepare_observation::native_rpc(
                        request.operation(),
                        self.native_http_for(
                            endpoint,
                            http::Method::POST,
                            url,
                            body,
                            super::super::provider_http::CONTROL_RESPONSE_BYTES,
                            (lane, request_capacity_class(request)),
                        ),
                    )
                    .await?;
                    if reads_status {
                        crate::receiver_failure::record_status(reply.status);
                    }
                    return self.complete_native_control(endpoint, request, reply).await;
                }
                let mut request_builder = self
                    .http
                    .post(url)
                    .header(auth.0, auth.1)
                    .header(
                        reqwest::header::ACCEPT,
                        format!(
                            "{}, {}, {}, {}, {}, {}",
                            crate::wire::AGENT_RESOURCES_STATUS_MEDIA_TYPE,
                            crate::wire::AGENT_COMPUTER_STATUS_MEDIA_TYPE,
                            crate::wire::AGENT_PROCESS_RESTART_STATUS_MEDIA_TYPE,
                            crate::wire::AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE,
                            crate::wire::GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE,
                            crate::wire::GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
                        ),
                    )
                    .json(request);
                if let Some(owner) = crate::owner_protocol::current_header()? {
                    request_builder =
                        request_builder.header(crate::owner_protocol::OWNER_HEADER, owner);
                }
                let response = request_builder.send().await.map_err(|error| {
                    if error.is_connect() || error.is_timeout() || error.is_request() {
                        crate::workspace_prepare_observation::transport(request.operation());
                    }
                    AdapterError::Unavailable(format!("runtime control request failed: {error}"))
                })?;
                if reads_status {
                    crate::receiver_failure::record_status(response.status());
                }
                super::super::provider_http::decode_control(response, request.operation()).await
            };
            let response = crate::file_read_diagnostics::transport(
                request.operation(),
                crate::file_read_diagnostics::TransportPhase::Control,
                async {
                    tokio::time::timeout(CONTROL_DEADLINE, exchange)
                        .await
                        .map_err(|_| {
                            crate::workspace_prepare_observation::transport(request.operation());
                            AdapterError::Unavailable("runtime control request timed out".into())
                        })?
                },
            )
            .await?;
            control_correlation::validate(request, &response)?;
            Ok(response)
        })
    }

    pub(super) async fn status_on_native_lease(
        &self,
        endpoint: &RuntimeEndpoint,
        status: &crate::RuntimeStatusRequest,
        lease: native_pool::NativeLease,
    ) -> crate::Result<ResponseFrame> {
        let request = RequestFrame::RuntimeStatus(status.clone());
        let body = serde_json::to_vec(&request)
            .map_err(|_| AdapterError::Rejected("runtime request could not be encoded".into()))?;
        let reply = self
            .native_http_once(
                endpoint,
                http::Method::POST,
                endpoint.control()?,
                body,
                super::super::provider_http::CONTROL_RESPONSE_BYTES,
                lease,
            )
            .await?;
        crate::receiver_failure::record_status(reply.status);
        self.complete_native_control(endpoint, &request, reply)
            .await
    }

    async fn complete_native_control(
        &self,
        endpoint: &RuntimeEndpoint,
        request: &RequestFrame,
        reply: native_transport::NativeHttpResponse,
    ) -> crate::Result<ResponseFrame> {
        let (_, token) = self.auth_header(endpoint);
        let response = decode_native_control_reply(request, reply.status, &reply.bytes, token)?;
        reply.recycle().await?;
        Ok(response)
    }
}

fn decode_native_control_reply(
    request: &RequestFrame,
    status: http::StatusCode,
    bytes: &[u8],
    token: &str,
) -> crate::Result<ResponseFrame> {
    let mut response = super::super::provider_http::decode_control_bytes(status, bytes)?;
    if let ResponseFrame::Failure(failure) = &mut response {
        if !token.is_empty() {
            failure.code = failure.code.replace(token, "[redacted]");
            failure.detail = failure.detail.replace(token, "[redacted]");
        }
    }
    control_correlation::validate(request, &response)?;
    Ok(response)
}

// Exhaustive classification prevents a new operation from silently borrowing reserve.
fn request_capacity_class(request: &RequestFrame) -> RuntimeWorkloadClass {
    match request {
        RequestFrame::RuntimeStatus(_)
        | RequestFrame::Resources
        | RequestFrame::ToolProxyStatus(_)
        | RequestFrame::WorkspaceRemovalSupport(_)
        | RequestFrame::ListAgentFiles(_)
        | RequestFrame::ReadAgentFile(_)
        | RequestFrame::CaptureAgent(_)
        | RequestFrame::ProveAgentProcessClosed(_)
        | RequestFrame::OpenAgent(_)
        | RequestFrame::BrowserControl(_)
        | RequestFrame::Browser(_)
        | RequestFrame::UploadAgentAttachment(_)
        | RequestFrame::WriteAgentFile(_)
        | RequestFrame::RenameAgentFile(_)
        | RequestFrame::DeleteAgentFile(_) => RuntimeWorkloadClass::Ordinary,
        RequestFrame::CacheSkillArchive(_)
        | RequestFrame::ReconcileWorkspaceRemoval(_)
        | RequestFrame::Install(_)
        | RequestFrame::BootstrapRestore(_)
        | RequestFrame::PrepareWorkspace(_)
        | RequestFrame::RecoverWorkspacePrepare(_)
        | RequestFrame::WorkspaceSetup(_)
        | RequestFrame::RemoveWorkspace(_)
        | RequestFrame::PrepareAgentResources(_)
        | RequestFrame::AddWorktree(_)
        | RequestFrame::RemoveWorktree(_)
        | RequestFrame::MaterializeAgentHome(_)
        | RequestFrame::InstallAgentSkill(_)
        | RequestFrame::RemoveAgentHome(_)
        | RequestFrame::CloseAgent(_)
        | RequestFrame::FenceAgentRestart(_)
        | RequestFrame::CloseConfirmedAgentOpen(_)
        | RequestFrame::Checkpoint(_)
        | RequestFrame::CheckpointForTeardown(_)
        | RequestFrame::ResumeCheckpointWriters(_)
        | RequestFrame::Restore(_)
        | RequestFrame::Credential(_)
        | RequestFrame::CredentialForReceiver { .. } => RuntimeWorkloadClass::Control,
    }
}
