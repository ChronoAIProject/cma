//! Reuse only an acknowledged assignment to the same runtime container incarnation.
use super::*;
use crate::agent_sandbox::native::PodBinding;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub(super) const MAX_ASSIGNMENTS: usize = 1024;

#[derive(Clone, Copy)]
pub(super) enum Readiness<'a> {
    Standard,
    Revive,
    Upgrade(&'a crate::agent_sandbox::native::TargetStartupExpectation),
}

impl<'a> Readiness<'a> {
    fn wait(
        self,
    ) -> (
        Duration,
        Option<&'a crate::agent_sandbox::native::TargetStartupExpectation>,
    ) {
        match self {
            // Node provisioning, retained disk attachment and the pinned image
            // pull can run serially before the original conversations reopen.
            Self::Revive => (Duration::from_secs(420), None),
            Self::Standard => (Duration::from_secs(180), None),
            Self::Upgrade(target) => (Duration::from_secs(180), Some(target)),
        }
    }
}

pub(super) struct Assignment {
    pub(super) pod: PodBinding,
    pub(super) request: ProviderSandboxRequest,
    pub(super) request_sha256: String,
    pub(super) native_home: Option<HomeVolumeAttachment>,
    pub(super) file_read: tokio::sync::Mutex<super::file_read::FileReadBinding>,
}

impl PartialEq for Assignment {
    fn eq(&self, other: &Self) -> bool {
        self.pod == other.pod
            && self.request == other.request
            && self.request_sha256 == other.request_sha256
    }
}
impl Eq for Assignment {}

impl Assignment {
    pub(super) fn for_request(
        pod: &PodBinding,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<Self>> {
        if pod
            .runtime_container_id
            .as_deref()
            .is_none_or(str::is_empty)
            || pod.runtime_restart_count.is_none_or(|count| count < 0)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            pod: pod.clone(),
            request: request.clone(),
            request_sha256: crate::provider_request_digest(request)?,
            native_home: None,
            file_read: Default::default(),
        }))
    }
}

impl AgentSandboxBackend {
    pub(super) async fn bind(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        if let Some(until) = request.funded_until {
            self.client
                .set_runtime_deadline(handle, request, until)
                .await?;
        }
        self.check_startup_hold_before_wait(handle, request, None)
            .await?;
        let mut timing = crate::agent_sandbox::provision_timing::ProvisionTiming::new();
        let ready = if self.client.native_claim_guard_enabled() {
            match self.client.wait_ready_for_create(handle).await {
                Ok(pod) => pod,
                Err(AdapterError::NativeClaimNotReady(
                    crate::agent_sandbox::native::NativeClaimGuardReason::CrashLoop,
                )) if self.client.runtime_startup_breaker_enabled() => {
                    if let Some(hold) = self.observe_waiting_crash_for_handle(handle).await {
                        return Err(hold);
                    }
                    return Err(AdapterError::NativeClaimNotReady(
                        crate::agent_sandbox::native::NativeClaimGuardReason::CrashLoop,
                    ));
                }
                Err(error) => return Err(error),
            }
        } else {
            self.wait_ready_with_breaker(handle, Readiness::Standard, None)
                .await?
        };
        timing.completed("wait_ready");
        if let Some(until) = request.funded_until {
            // Readiness can consume the remaining window; never bind expired work.
            crate::agent_sandbox::native::funding::deadline(until)?;
        }
        let result = self.assign_and_bind(handle, &ready, request).await;
        timing.completed("assign_and_bind");
        result
    }

    pub(super) fn acknowledged_assignment(
        &self,
        handle: &RuntimeHandle,
        pod: &PodBinding,
        request: &ProviderSandboxRequest,
    ) -> Result<bool> {
        Ok(self.assignment_fallback(handle, pod, request)?.is_none())
    }

    pub(super) fn assignment_fallback(
        &self,
        handle: &RuntimeHandle,
        pod: &PodBinding,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<&'static str>> {
        let Some(candidate) = Assignment::for_request(pod, request)? else {
            return Ok(Some("missing_pod_incarnation"));
        };
        let assignments = self.assignments.lock().unwrap();
        Ok(match assignments.get(handle).map(Arc::as_ref) {
            None => Some("missing_assignment"),
            Some(current) if current == &candidate => None,
            Some(current) if current.pod != candidate.pod => Some("changed_pod"),
            Some(_) => Some("changed_request"),
        })
    }

    pub(super) fn forget_assignment(&self, handle: &RuntimeHandle) {
        self.assignments.lock().unwrap().remove(handle);
        self.startup_breaker.reset(handle);
    }

    /// Adopts a runtime that has no persisted native home attachment.
    pub(super) async fn adopt_unattached(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<Option<RuntimeObservation>> {
        let Some(object) = timed(
            Stage::NativeIdentity,
            self.client.validate_request(handle, request),
        )
        .await?
        else {
            return Ok(None);
        };
        self.bind_adopted(handle, request, &object, None).await?;
        // The first object authorized binding, but readiness and assignment can
        // change while that operation waits. Revalidate the exact provider
        // object before exposing a current Running observation.
        timed(
            Stage::NativeIdentity,
            self.refreshed_adoption_observation(handle, request, None),
        )
        .await
    }

    /// Adopts a native VCT runtime from its persisted home attachment rather
    /// than rediscovering that home through Kubernetes reads.
    pub(super) async fn adopt_persisted_home(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<RuntimeObservation>> {
        let object = cma_sandbox_contract::reopen_diagnostics::measure(
            "pre_bind_graph",
            timed(
                Stage::NativeIdentity,
                self.client
                    .validate_native_request_with_home(handle, request, home),
            ),
        )
        .await?;
        self.bind_adopted(handle, request, &object, Some(home))
            .await?;
        // Binding may wait or deliver bootstrap. Its earlier observation cannot
        // authorize the returned runtime after either boundary completes.
        cma_sandbox_contract::reopen_diagnostics::measure(
            "post_bind_refresh",
            timed(
                Stage::NativeIdentity,
                self.refreshed_adoption_observation(handle, request, Some(home)),
            ),
        )
        .await
    }

    pub(super) fn bind_adopted<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: &'a ProviderSandboxRequest,
        observed: &'a DynamicObject,
        retained_home: Option<&'a HomeVolumeAttachment>,
    ) -> Pin<Box<impl Future<Output = Result<()>> + 'a>> {
        // Keep the binding future out of the adoption caller's stack frame.
        Box::pin(async move {
            // The caller has freshly validated the original Claim/Sandbox/PVC and
            // complete request. A receipt never replaces that current authority proof.
            self.check_startup_hold_before_wait(handle, request, Some(observed))
                .await?;
            let ready = cma_sandbox_contract::reopen_diagnostics::measure(
                "fallback_readiness",
                timed(
                    Stage::NativeReadiness,
                    self.wait_ready_with_breaker(handle, Readiness::Standard, None),
                ),
            )
            .await?;
            let (_, _, pod) = &ready;
            let candidate = Assignment::for_request(pod, request)?;
            let acknowledged = candidate.as_ref().is_some_and(|candidate| {
                self.assignments
                    .lock()
                    .unwrap()
                    .get(handle)
                    .map(Arc::as_ref)
                    == Some(candidate)
            });
            if acknowledged {
                // Policy is a live admission authority. Check it before binding
                // transport; the post-bind refresh cannot make an old bind safe.
                self.client.verify_explicit_runtime_policy(observed).await?;
                return self.bind_transport(handle, request).await;
            }
            if self.client.runtime_startup_breaker_enabled() {
                if let Some(home) = retained_home {
                    self.recover_startup_hold(handle, request, home, pod).await;
                }
            }
            cma_sandbox_contract::reopen_diagnostics::measure(
                "assignment_and_bind",
                self.assign_and_bind(handle, &ready, request),
            )
            .await
        })
    }

    async fn recover_startup_hold(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        pod: &PodBinding,
    ) {
        let Some(incarnation) = crate::agent_sandbox::native::startup_incarnation(pod) else {
            return;
        };
        if !self.startup_breaker.needs_recovery(handle, &incarnation)
            || self.assignments.lock().unwrap().contains_key(handle)
        {
            return;
        }
        let Ok(identity) = crate::hosted::deployment_bridge::provider_request_identity(request) else {
            return;
        };
        let Some(history) = self.client.startup_history(pod).await else {
            return;
        };
        // Read the retained authority and the exact current binding again after
        // reading history. A stale generation or a replacement must not open a hold.
        let Ok(proof) = self
            .client
            .native_runtime_proof(handle, request, home)
            .await
        else {
            return;
        };
        if proof.pod() != pod || !proof.matches(request, home).unwrap_or(false) {
            return;
        }
        // A serving or assignment proof acquired during the read wins. The
        // breaker itself serializes concurrent observations and their deadline.
        let assignments = self.assignments.lock().unwrap();
        if !assignments.contains_key(handle) {
            self.startup_breaker.recover(
                handle,
                &incarnation,
                identity.sandbox_id,
                identity.generation,
                history,
            );
        }
    }

    pub(super) async fn check_startup_hold_before_wait(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        observed: Option<&DynamicObject>,
    ) -> Result<()> {
        if !self.client.runtime_startup_breaker_enabled()
            || self.startup_breaker.failure(handle).is_none()
        {
            return Ok(());
        }
        let owned;
        let observed = match observed {
            Some(observed) => observed,
            None => {
                let Ok(Some(object)) = self.client.get(handle).await else {
                    return Ok(());
                };
                owned = object;
                &owned
            }
        };
        if let Some(hold) = self
            .startup_hold_before_wait(handle, request, observed)
            .await
        {
            return Err(hold);
        }
        Ok(())
    }

    pub(super) async fn wait_ready_with_breaker(
        &self,
        handle: &RuntimeHandle,
        readiness: Readiness<'_>,
        resumed_generation: Option<u64>,
    ) -> Result<(DynamicObject, Pod, PodBinding)> {
        let (timeout, target) = readiness.wait();
        match self
            .client
            .wait_ready_for_target_generation(handle, timeout, target, resumed_generation)
            .await?
        {
            crate::agent_sandbox::native::WaitReadyOutcome::Ready(ready) => Ok(ready),
            crate::agent_sandbox::native::WaitReadyOutcome::TargetStartupExited(exit) => {
                tracing::warn!(
                    sandbox_uid = %exit.sandbox_uid,
                    pod_uid = %exit.pod_uid,
                    generation = exit.generation,
                    target_image = %exit.target_image,
                    container_id = %exit.container_id,
                    exit_code = exit.exit_code,
                    reason = exit.reason.as_deref(),
                    "admitted target runtime container exited nonzero before becoming ready"
                );
                Err(AdapterError::RuntimeTargetStartupExited(exit))
            }
            crate::agent_sandbox::native::WaitReadyOutcome::WaitingBlocked {
                reason,
                boot,
                termination,
            } => {
                if self.client.runtime_startup_breaker_enabled() {
                    if let Some(boot) = boot.as_deref() {
                        self.startup_breaker.reset_boot(handle, boot);
                        self.startup_breaker
                            .observe_waiting(handle, boot, termination);
                        if let Some(hold) = self.startup_breaker.hold_before_wait(handle) {
                            return Err(hold);
                        }
                    }
                }
                Err(AdapterError::Unavailable(format!(
                    "Sandbox runtime container is stuck in {reason}"
                )))
            }
        }
    }

    async fn observe_waiting_crash_for_handle(
        &self,
        handle: &RuntimeHandle,
    ) -> Option<AdapterError> {
        if !self.startup_breaker.has_uninspected_delivery(handle) {
            return self.startup_breaker.hold_before_wait(handle);
        }
        let (boot, termination) = self.client.startup_waiting_evidence(handle).await?;
        self.startup_breaker.reset_boot(handle, &boot);
        self.startup_breaker
            .observe_waiting(handle, &boot, termination);
        self.startup_breaker.hold_before_wait(handle)
    }

    async fn startup_hold_before_wait(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        observed: &DynamicObject,
    ) -> Option<AdapterError> {
        // Optional evidence must never replace the ordinary authority/readiness
        // path with a new error. An acknowledged delivery uses that path too.
        let (boot, ready) = self.client.startup_boot(observed).await?;
        if let Some(pod) = &ready {
            if self.acknowledged_assignment(handle, pod, request).ok()? {
                return None;
            }
        }
        self.startup_breaker.reset_boot(handle, &boot);
        if let Some(pod) = &ready {
            if let Some(current) = crate::agent_sandbox::native::startup_incarnation(pod) {
                if let Some(delivered) = self.startup_breaker.evidence_needed(handle, &current) {
                    let evidence = self.client.startup_termination(pod).await?;
                    self.startup_breaker.observe(handle, &delivered, evidence);
                }
            }
        }
        self.startup_breaker.hold_before_wait(handle)
    }

    pub(super) async fn assign_and_bind(
        &self,
        handle: &RuntimeHandle,
        ready: &(DynamicObject, Pod, PodBinding),
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        let (_, _, pod) = ready;
        let enabled = self.client.runtime_startup_breaker_enabled();
        let identity = enabled
            .then(|| crate::hosted::deployment_bridge::provider_request_identity(request).ok())
            .flatten();
        let incarnation = enabled
            .then(|| crate::agent_sandbox::native::startup_incarnation(pod))
            .flatten();
        if enabled {
            self.startup_breaker
                .reset_boot(handle, crate::agent_sandbox::native::startup_boot_identity(pod));
            if let Some(current) = &incarnation {
                if let Some(delivered) = self.startup_breaker.evidence_needed(handle, current) {
                    if let Some(evidence) = self.client.startup_termination(pod).await {
                        self.startup_breaker.observe(handle, &delivered, evidence);
                    }
                }
            }
            self.startup_breaker.admit(handle)?;
        }
        self.assignments.lock().unwrap().remove(handle);
        let assigned = timed(
            Stage::NativeAssignment,
            self.client.assign_pool_runtime(handle, ready, request),
        )
        .await?;
        if let Some((receipt, confirmation, native_home)) = assigned {
            if let (Some(incarnation), Some(identity)) = (incarnation, identity) {
                self.startup_breaker.delivered(
                    handle,
                    incarnation,
                    identity.sandbox_id,
                    identity.generation,
                    std::time::SystemTime::now(),
                );
            }
            if let Some(mut candidate) = Assignment::for_request(pod, request)? {
                candidate.native_home = native_home;
                let mut assignments = self.assignments.lock().unwrap();
                if assignments.len() >= MAX_ASSIGNMENTS {
                    assignments.pop_first();
                }
                assignments.insert(handle.clone(), Arc::new(candidate));
            }
            if let Some(bootstrap) = confirmation {
                if let Err(error) = self
                    .client
                    .confirm_staging_startup_failure(handle, pod, bootstrap, &receipt)
                    .await
                {
                    tracing::warn!(%error, "staging startup failure confirmation did not complete");
                }
            }
        }
        self.bind_transport(handle, request).await
    }

    pub(super) async fn bind_transport(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> Result<()> {
        let identity = crate::hosted::deployment_bridge::provider_request_identity(request)?;
        self.transport
            .bind_native_runtime(
                handle,
                &identity.sandbox_id,
                &crate::provider_request_digest(request)?,
            )
            .await
    }
}

#[cfg(test)]
#[path = "startup_headroom_tests.rs"]
mod startup_headroom_tests;

impl AgentSandboxBackend {
    pub fn new(client: AgentSandboxClient, transport: Arc<dyn HostedControlTransport>) -> Self {
        Self {
            client,
            transport,
            assignments: Default::default(),
            single_exchange_file_reads: false,
            startup_breaker: Default::default(),
        }
    }
}
