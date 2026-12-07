//! A captured reply cannot outlive its native authority or process assignment.
use super::*;

impl AgentSandboxBackend {
    pub(super) async fn exchange_bound_status(
        &self,
        handle: &RuntimeHandle,
        sandbox_id: &str,
        generation: u64,
        home_identity: &str,
        frame: RequestFrame,
    ) -> Result<ResponseFrame> {
        let assigned = self.assignments.lock().unwrap().get(handle).cloned();
        if let Some(assigned) = &assigned {
            let identity = crate::hosted::provider_request_identity(&assigned.request)?;
            if sandbox_id != identity.sandbox_id
                || generation != identity.generation
                || assigned
                    .request
                    .metadata
                    .get("cma/home-identity")
                    .map(String::as_str)
                    != Some(home_identity)
            {
                return Err(AdapterError::Rejected(
                    "status request differs from its acknowledged assignment".into(),
                ));
            }
        } else {
            if matches!(&frame, RequestFrame::PreparedAgentStatus(_)) {
                return Err(AdapterError::Unavailable(
                    "native status requires a fresh acknowledged assignment".into(),
                ));
            }
            // Eviction or a missing incarnation requires adoption/bootstrap to
            // supply a new acknowledgement; it must not bypass native proof.
            let object = self
                .client
                .get(handle)
                .await?
                .ok_or_else(|| AdapterError::Unavailable("status runtime is absent".into()))?;
            if object
                .annotations()
                .contains_key(crate::agent_sandbox::NATIVE_HOME_ANNOTATION)
            {
                return Err(AdapterError::Unavailable(
                    "native status requires a fresh acknowledged assignment".into(),
                ));
            }
        }
        let exchange = self.transport.exchange(handle, frame);
        let response = match &assigned {
            Some(assigned) => {
                crate::agent_sandbox::relay_readiness_retry::bind(
                    handle,
                    &assigned.pod,
                    &assigned.request,
                    generation,
                    &assigned.request_sha256,
                    exchange,
                )
                .await?
            }
            None => exchange.await?,
        };
        if let Some(assigned) = assigned {
            crate::file_read_diagnostics::measure(
                crate::file_read_diagnostics::Stage::StatusPostValidation,
                timed(Stage::NativeIdentity, async {
                    let pod = if let Some(home) = &assigned.native_home {
                        let (proof, policy) = tokio::join!(
                            self.client
                                .native_runtime_proof(handle, &assigned.request, home),
                            self.client.verify_native_runtime_policy(handle, home),
                        );
                        let proof = proof?;
                        self.client
                            .complete_native_runtime_policy(home, proof.member(), policy)?;
                        proof.pod().clone()
                    } else {
                        let object = self
                            .client
                            .validate_request(handle, &assigned.request)
                            .await?
                            .ok_or_else(|| {
                                AdapterError::Unavailable("status runtime disappeared".into())
                            })?;
                        self.client.verify_explicit_runtime_policy(&object).await?;
                        self.client.pod_binding(handle).await?
                    };
                    // Bootstrap can replay the same assignment while status is in flight.
                    // Compare its authority after the fresh Pod and policy reads.
                    if pod != assigned.pod
                        || self.assignments.lock().unwrap().get(handle) != Some(&assigned)
                    {
                        return Err(AdapterError::Rejected(
                            "native status assignment changed during exchange".into(),
                        ));
                    }
                    Ok(())
                }),
            )
            .await?;
        }
        Ok(response)
    }
    pub(super) async fn exchange_frame(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        match request {
            RequestFrame::RuntimeStatus(status) => {
                let (sandbox_id, generation, home_identity) = (
                    status.sandbox_id.clone(),
                    status.generation,
                    status.home_identity.clone(),
                );
                self.exchange_bound_status(
                    handle,
                    &sandbox_id,
                    generation,
                    &home_identity,
                    RequestFrame::RuntimeStatus(status),
                )
                .await
            }
            RequestFrame::PreparedAgentStatus(status) => {
                let (sandbox_id, generation, home_identity) = (
                    status.sandbox_id.clone(),
                    status.generation,
                    status.home_identity.clone(),
                );
                self.exchange_bound_status(
                    handle,
                    &sandbox_id,
                    generation,
                    &home_identity,
                    RequestFrame::PreparedAgentStatus(status),
                )
                .await
            }
            other => self.transport.exchange(handle, other).await,
        }
    }

    pub(super) fn exchange_admitted_frame<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        if !request.belongs_to(policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "native exchange request ownership",
            }
            .into());
        }
        if matches!(
            &*request,
            RequestFrame::RuntimeStatus(_) | RequestFrame::PreparedAgentStatus(_)
        ) {
            // Status must retain exchange_bound_status's assignment and Pod
            // checks. Its native reads do not yet have admitted ports.
            return Err(AdmittedError::Unsupported(
                "native status validation requires admitted reads",
            ));
        }
        self.transport.exchange_admitted(handle, request, policy)
    }
}
