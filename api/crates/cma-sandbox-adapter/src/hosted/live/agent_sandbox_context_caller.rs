//! One-operation native authority and process inspection.
use crate::hosted::RetainedPredecessor;
use super::*;
use crate::agent_sandbox::native::NativeRuntimeProof;
use crate::hosted::live::inspection_timing;
use crate::native_context_policy::{
    native_context_hydration_matches, native_context_publication, native_context_refresh_delay,
    native_context_state, NativeContextPublication, ADOPTION_REFRESH_ATTEMPTS,
};
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

pub struct NativeRuntimeHydration {
    pub(super) request: ProviderSandboxRequest,
    pub(super) pod: crate::agent_sandbox::native::PodBinding,
    pub(super) boot_verified: bool,
    pub(super) prior_assignment: Option<Arc<binding::Assignment>>,
}

impl NativeRuntimeHydration {
    pub(crate) fn request(&self) -> &ProviderSandboxRequest {
        &self.request
    }
}

pub(super) fn observation(object: &DynamicObject) -> Result<RuntimeObservation> {
    let identity = crate::hosted::deployment_bridge::provider_metadata_identity(object.annotations())?;
    let state = native_context_state(
        object.metadata.deletion_timestamp.is_some(),
        object.data.pointer("/spec/operatingMode").and_then(serde_json::Value::as_str),
        crate::agent_sandbox::native::ready(object),
    );
    Ok(RuntimeObservation {
        sandbox_id: identity.sandbox_id,
        generation: identity.generation,
        handle: crate::agent_sandbox::native::handle(object)?,
        image_sha256: identity.image_sha256,
        spec_fingerprint: identity.spec_fingerprint,
        runtime_contract: identity.runtime_contract,
        lifecycle: RuntimeLifecycle {
            state: state.into(),
            reason: None,
        },
    })
}

impl AgentSandboxBackend {
    /// Read the Sandbox again after readiness/assignment. The object used to
    /// authorize binding is deliberately not reused as the running observation:
    /// Kubernetes may have returned Pending immediately before the controller
    /// published Ready. Only a bounded Pending retry is allowed; identity and
    /// ownership failures remain fail-closed.
    pub(super) async fn refreshed_adoption_observation(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: Option<&HomeVolumeAttachment>,
    ) -> Result<Option<RuntimeObservation>> {
        let started = Instant::now();
        for attempt in 0..ADOPTION_REFRESH_ATTEMPTS {
            let observed = match home {
                Some(home) => Some(
                    self.client
                        .validate_native_request_with_home(handle, request, home)
                        .await?,
                ),
                None => self.client.validate_request(handle, request).await?,
            };
            let Some(object) = observed else {
                return Ok(None);
            };
            let observed = observation(&object)?;
            if observed.lifecycle.is_running() {
                cma_sandbox_contract::reopen_diagnostics::measure(
                    "post_bind_policy",
                    self.client.verify_explicit_runtime_policy(&object),
                )
                .await?;
                return Ok(Some(observed));
            }
            if !observed.lifecycle.state.eq_ignore_ascii_case("pending") {
                return Ok(Some(observed));
            }
            if let Some(delay) = native_context_refresh_delay(attempt, started.elapsed().as_nanos()) {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
        }
        Err(AdapterError::Unavailable(
            "Sandbox readiness is still pending".into(),
        ))
    }

    pub(super) async fn hydrate_native_runtime(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        boot_id: Option<&str>,
    ) -> Result<NativeRuntimeHydration> {
        let prior_assignment = self.assignments.lock().unwrap().get(handle).cloned();
        let member = self
            .client
            .get(handle)
            .await?
            .ok_or_else(|| AdapterError::Unavailable("bound Sandbox is absent".into()))?;
        let digest = member
            .annotations()
            .get("cma/native-runtime-request-sha256")
            .ok_or_else(|| {
                AdapterError::Rejected("bound Sandbox lacks its request digest".into())
            })?;
        let request = request.retained_predecessor_for_digest(
            member
                .annotations()
                .get("cma/runtime-contract")
                .map(String::as_str),
            digest,
        )?;
        let (proof, policy) = tokio::join!(
            self.client.native_runtime_proof(handle, &request, home),
            self.client.verify_native_runtime_policy(handle, home),
        );
        let proof = proof?;
        self.client
            .complete_native_runtime_policy(home, proof.member(), policy)?;
        let observed = observation(proof.member())?;
        if !native_context_hydration_matches(
            proof.matches(&request, home)?,
            observed.lifecycle.is_running(),
            proof.pod().runtime_container_id.as_deref(),
            proof.pod().runtime_restart_count,
        ) {
            return Err(AdapterError::Rejected(
                "bound Sandbox receiver changed".into(),
            ));
        }
        if let Some(boot_id) = boot_id {
            let status = RuntimeStatusRequest {
                sandbox_id: observed.sandbox_id,
                generation: observed.generation,
                home_identity: home.identity()?,
            };
            self.transport
                .prove_native_runtime_boot(handle, proof.pod(), digest, &status, boot_id)
                .await?;
        }
        Ok(NativeRuntimeHydration {
            request,
            pod: proof.pod().clone(),
            boot_verified: boot_id.is_some(),
            prior_assignment,
        })
    }

    /// The recorded boot answered on the exact current receiver. Publish that
    /// proof with the transport and hosted state without another bootstrap.
    pub(super) fn publish_verified_assignment(
        &self,
        handle: &RuntimeHandle,
        hydration: &NativeRuntimeHydration,
        home: &HomeVolumeAttachment,
    ) -> Result<()> {
        let mut candidate = binding::Assignment::for_request(&hydration.pod, &hydration.request)?
            .ok_or_else(|| {
            AdapterError::Rejected("retained receiver lacks its incarnation".into())
        })?;
        candidate.native_home = Some(home.clone());
        let mut assignments = self.assignments.lock().unwrap();
        let current = assignments.get(handle);
        // A new assignment or invalidation during the proof wins.
        match native_context_publication(
            current.map(|entry| (**entry == candidate, entry.native_home == candidate.native_home)),
            current.map(Arc::as_ptr) == hydration.prior_assignment.as_ref().map(Arc::as_ptr),
            assignments.len(),
            binding::MAX_ASSIGNMENTS,
        ) {
            NativeContextPublication::Reuse => return Ok(()),
            NativeContextPublication::Changed => {
                return Err(AdapterError::Rejected(
                    "retained assignment changed before publication".into(),
                ));
            }
            NativeContextPublication::Publish => {}
            NativeContextPublication::EvictAndPublish => {
                assignments.pop_first();
            }
        }
        assignments.insert(handle.clone(), Arc::new(candidate));
        Ok(())
    }

    pub(super) async fn bind_resumed(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        readiness: binding::Readiness<'_>,
    ) -> Result<()> {
        self.check_startup_hold_before_wait(handle, request, None)
            .await?;
        let mut poll_timing = (!self.client.has_reflector())
            .then(|| crate::agent_sandbox::resume_timing::ResumeTiming::new(handle));
        let resumed_generation = request
            .metadata
            .get("cma/runtime-generation")
            .and_then(|value| value.parse::<u64>().ok());
        let ready = self
            .wait_ready_with_breaker(handle, readiness, resumed_generation)
            .await?;
        if let Some(timing) = &mut poll_timing {
            timing.completed("wait_ready");
        }
        if let Some(until) = request.funded_until {
            // Readiness can consume the remaining window; never bind expired work.
            crate::agent_sandbox::native::funding::deadline(until)?;
        }
        self.assign_and_bind(handle, &ready, request).await
    }

    pub(super) async fn inspect_native_context(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
    ) -> Result<Option<RuntimeInspection>> {
        self.inspect_native_context_after(
            handle,
            request,
            home,
            &cma_sandbox_contract::inspection_admission::InspectionAdmission::ready(),
        )
        .await
    }

    pub(super) async fn inspect_native_context_after(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        admission: &cma_sandbox_contract::inspection_admission::InspectionAdmission,
    ) -> Result<Option<RuntimeInspection>> {
        let result = self
            .inspect_native_context_inner(handle, request, home, admission)
            .await;
        if self.client.runtime_startup_breaker_enabled()
            && matches!(&result, Err(AdapterError::Unavailable(_)))
        {
            if let Some(failure) = self.startup_breaker.failure(handle) {
                return Err(AdapterError::RuntimeStartupHold(failure));
            }
        }
        result
    }

    async fn inspect_native_context_inner(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &HomeVolumeAttachment,
        admission: &cma_sandbox_contract::inspection_admission::InspectionAdmission,
    ) -> Result<Option<RuntimeInspection>> {
        if !home.request.policy.is_native_vct() {
            return Ok(None);
        }
        let inspection = NativeStatusInspection {
            admission,
            backend: self,
            handle,
            request,
            home,
        };
        if let Some(inspected) = self.transport.inspect_native_status(&inspection).await? {
            return Ok(Some(inspected));
        }
        let Some(proof) = inspection.prove().await? else {
            return Ok(None);
        };
        let response = inspection_timing::measure(
            &home.request.sandbox_id,
            "native_status_exchange",
            self.transport
                .exchange(handle, RequestFrame::RuntimeStatus(proof.request().clone())),
        )
        .await?;
        inspection.complete(proof, response).await.map(Some)
    }
}

/// Opaque call-local operation. Only this backend can construct its fresh proof;
/// transports may opt in after taking exclusive ownership of a reusable stream.
pub struct NativeStatusInspection<'a> {
    admission: &'a cma_sandbox_contract::inspection_admission::InspectionAdmission,
    backend: &'a AgentSandboxBackend,
    handle: &'a RuntimeHandle,
    request: &'a ProviderSandboxRequest,
    home: &'a HomeVolumeAttachment,
}

/// Not cloneable and never retained in transport state. Consumed by one reply.
pub(crate) struct NativeStatusProof {
    observation: RuntimeObservation,
    pod: crate::agent_sandbox::native::PodBinding,
    request: RuntimeStatusRequest,
}

impl NativeStatusInspection<'_> {
    pub(crate) fn complete(
        &self,
        proof: NativeStatusProof,
        response: ResponseFrame,
    ) -> Pin<Box<impl Future<Output = Result<RuntimeInspection>> + '_>> {
        // Keep the post-reply graph future out of the exchange's inline state.
        Box::pin(async move {
            let (backend, handle, request, home) =
                (self.backend, self.handle, self.request, self.home);
            // The captured reply must still belong to the exact graph and process
            // that authorized dispatch. These reads cannot bootstrap or rebind it.
            let current = inspection_timing::measure(
                &home.request.sandbox_id,
                "post_status_graph",
                timed(
                    Stage::NativeIdentity,
                    backend.client.native_runtime_proof(handle, request, home),
                ),
            )
            .await?;
            // This fresh policy read follows graph completion. An earlier policy
            // success cannot authorize a later graph after the definition changes.
            inspection_timing::measure(
                &home.request.sandbox_id,
                "post_status_policy",
                backend
                    .client
                    .verify_explicit_runtime_policy(current.member()),
            )
            .await?;
            if !current.matches(request, home)?
                || current.pod() != proof.pod()
                || observation(current.member())? != proof.observation
                || !backend.acknowledged_assignment(handle, current.pod(), request)?
            {
                return Err(AdapterError::Rejected(
                    "native authority changed during status exchange".into(),
                ));
            }
            let inspected = proof.complete(response)?;
            backend.startup_breaker.reset(handle);
            Ok(inspected)
        })
    }

    pub(crate) fn shares_client(&self, client: &AgentSandboxClient) -> bool {
        self.backend.client.shares_runtime_authority(client)
    }

    pub(crate) fn handle(&self) -> &RuntimeHandle {
        self.handle
    }

    pub(crate) fn identity(&self) -> Result<(String, String)> {
        Ok((
            crate::hosted::deployment_bridge::provider_request_identity(self.request)?.sandbox_id,
            crate::provider_request_digest(self.request)?,
        ))
    }

    fn read_authority(
        &self,
    ) -> Pin<Box<impl Future<Output = (Result<NativeRuntimeProof>, Result<()>)> + '_>> {
        let (backend, handle, request, home) = (self.backend, self.handle, self.request, self.home);
        // Keep the joined authority reads off the reused status exchange's stack.
        Box::pin(async move {
            tokio::join!(
                inspection_timing::measure(
                    &home.request.sandbox_id,
                    "native_authority_graph",
                    backend.client.native_runtime_proof(handle, request, home),
                ),
                inspection_timing::measure(
                    &home.request.sandbox_id,
                    "native_runtime_policy",
                    backend.client.verify_native_runtime_policy(handle, home),
                ),
            )
        })
    }

    pub(crate) async fn prove(&self) -> Result<Option<NativeStatusProof>> {
        let (backend, handle, request, home) = (self.backend, self.handle, self.request, self.home);
        let (proof, policy) = self.read_authority().await;
        // Never carry a completed observation across an admission wait. The
        // common case hides slow native reads behind parent loading; the other
        // timing order repeats the reads after validation, retaining freshness.
        let (proof, policy) = if self.admission.is_ready() {
            (proof, policy)
        } else {
            self.admission.wait().await?;
            self.read_authority().await
        };
        // Consume graph errors and the bootstrap fallback before policy errors,
        // preserving the original authority/error precedence of this operation.
        let proof = proof?;
        let fallback = if !proof.matches(request, home)? {
            Some("graph_mismatch")
        } else {
            backend.assignment_fallback(handle, proof.pod(), request)?
        };
        cma_sandbox_contract::reopen_diagnostics::native_branch(
            fallback.unwrap_or("acknowledged_assignment"),
            proof.pod(),
        );
        if fallback.is_some() {
            // An initial/replaced process must run the original bootstrap protocol.
            return Ok(None);
        }
        backend
            .client
            .complete_native_runtime_policy(home, proof.member(), policy)?;
        if !backend.acknowledged_assignment(handle, proof.pod(), request)? {
            return Err(AdapterError::Unavailable(
                "runtime assignment retired during inspection".into(),
            ));
        }
        backend.bind_transport(handle, request).await?;
        let observed = observation(proof.member())?;
        let identity = crate::hosted::deployment_bridge::provider_request_identity(request)?;
        let status_request = RuntimeStatusRequest {
            sandbox_id: identity.sandbox_id,
            generation: identity.generation,
            home_identity: home.identity()?,
        };
        Ok(Some(NativeStatusProof {
            observation: observed,
            pod: proof.pod().clone(),
            request: status_request,
        }))
    }
}

impl NativeStatusProof {
    pub(crate) fn pod(&self) -> &crate::agent_sandbox::native::PodBinding {
        &self.pod
    }

    pub(crate) fn request(&self) -> &RuntimeStatusRequest {
        &self.request
    }

    pub(crate) fn complete(self, response: ResponseFrame) -> Result<RuntimeInspection> {
        let ResponseFrame::RuntimeStatus(status) = response else {
            return Err(AdapterError::unexpected_reply("runtime status"));
        };
        status.validate_for(&self.request)?;
        Ok(RuntimeInspection {
            observation: self.observation,
            status: Some(status),
        })
    }
}
