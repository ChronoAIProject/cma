//! A captured reply cannot outlive its native authority or process assignment.
use super::*;
use crate::{
    native_runtime_proof::{native_status_reply_is_current, native_status_target},
    runtime_proof_policy::{
        native_status_admission, native_status_requires_assignment, native_status_scope,
        NativeStatusAdmission,
    },
};

impl AgentSandboxBackend {
    // formal: blocked — Use the acknowledged assignment and live provider proof before releasing status. | Native assignment lock, exact provider validation and relay exchange | Preserve the prepared and unacknowledged refusals, named ownership validation and the final Pod and assignment checks. | agent_sandbox::native::pool::backend_tests::assignment_cache::native_proof_tests::native_status::inflight::bound_status_accepts_an_identical_assignment_replay_during_exchange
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
            if !native_status_scope(
                (sandbox_id, generation, home_identity),
                (
                    &identity.sandbox_id,
                    identity.generation,
                    assigned
                        .request
                        .metadata
                        .get("cma/home-identity")
                        .map(String::as_str),
                ),
            ) {
                return Err(AdapterError::Rejected(
                    "status request differs from its acknowledged assignment".into(),
                ));
            }
        } else {
            let prepared = matches!(&frame, RequestFrame::PreparedAgentStatus(_));
            if native_status_requires_assignment(prepared, false) {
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
            let native_home = object
                .annotations()
                .contains_key(crate::agent_sandbox::native::NATIVE_HOME_ANNOTATION);
            if native_status_requires_assignment(prepared, native_home) {
                return Err(AdapterError::Unavailable(
                    "native status requires a fresh acknowledged assignment".into(),
                ));
            }
        }
        let exchange = self.transport.exchange(handle, frame);
        let response = match &assigned {
            Some(assigned) => {
                crate::agent_sandbox::native::relay_readiness_retry::bind(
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
            cma_sandbox_contract::file_read_diagnostics::measure(
                cma_sandbox_contract::file_read_diagnostics::Stage::StatusPostValidation,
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
                    if !native_status_reply_is_current(&pod, &assigned.pod, || {
                        self.assignments.lock().unwrap().get(handle) == Some(&assigned)
                    }) {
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
    // formal: blocked — Send exact status frames through the acknowledged-binding port. | Runtime Wire frame and Hosted transport | Pass the original request and scope to status; send other wire operations through the existing transport. | agent_sandbox::native::pool::backend_tests::prepared_status_requires_assignment_even_without_native_home_annotation
    pub(super) async fn exchange_frame(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame> {
        let Some((sandbox_id, generation, home_identity)) = native_status_target(&request)
            .map(|(sandbox, generation, home)| (sandbox.to_owned(), generation, home.to_owned()))
        else {
            return self.transport.exchange(handle, request).await;
        };
        self.exchange_bound_status(handle, &sandbox_id, generation, &home_identity, request)
            .await
    }

    // formal: blocked — Admit this exact owned request to the supported transport. | Ingress ownership witness and Runtime Wire frame | Check the supplied policy and refuse both native status variants until their reads have admitted ports. | hosted::live::agent_sandbox_backend::ingress_tests::b6_ingress_native_status_refuses_before_wire_or_native_reads_under_pressure
    pub(super) fn exchange_admitted_frame<'a>(
        &'a self,
        handle: &'a RuntimeHandle,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> std::result::Result<AdmittedOperation<'a, ResponseFrame>, AdmittedError> {
        match native_status_admission(
            request.belongs_to(policy),
            native_status_target(&request).is_some(),
        ) {
            NativeStatusAdmission::InvalidPlan => Err(AdmissionRefusal::InvalidPlan {
                phase: "native exchange request ownership",
            }
            .into()),
            NativeStatusAdmission::RequiresAdmittedReads => Err(AdmittedError::Unsupported(
                "native status validation requires admitted reads",
            )),
            NativeStatusAdmission::Exchange => {
                self.transport.exchange_admitted(handle, request, policy)
            }
        }
    }
}
