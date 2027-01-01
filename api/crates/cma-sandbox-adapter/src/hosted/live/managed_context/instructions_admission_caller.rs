use super::*;
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, IngressWorkScope, OwnedWork,
};
use crate::managed_context_admitted_transport::complete_owned;
use crate::hosted_managed_context_policy::{
    instruction_decode_capacity, instruction_reply_route, InstructionReplyObservation,
    InstructionReplyRoute,
};

pub(super) use crate::managed_context_instructions::MAX_INSTRUCTIONS;
use crate::managed_context_instructions::{
    instruction_bytes_match, instruction_read,
};

impl HostedContextRefresh {
    // formal: blocked — Confirm the original retained file after current runtime and bounded path checks. | Owned provider read and base64/digest verification | Require the exact requested status and file before comparing the decoded original content. | hosted::live::managed_context::instructions_admission::tests::instruction_confirmation_preserves_validation_and_owned_failures
    pub(in crate::hosted::live) fn confirm_instructions_admitted<'a>(
        &'a self,
        expected: &'a str,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, ()>, AdmittedError> {
        self.require_owner(policy)?;
        let owned_policy = policy.clone();
        AdmittedOperation::from_owned(
            policy,
            IngressClass::Data,
            AllocationPlan::checked(
                "instruction confirmation request",
                &[
                    self.0.identity.sandbox_id.len(),
                    self.0.identity.home_identity.len(),
                    // validate_for constructs one of these fixed diagnostics.
                    "runtime status identity is invalid"
                        .len()
                        .max("runtime status does not prove the requested identity".len()),
                ],
            )?,
            move |scope| async move {
                let policy = &owned_policy;
                let status = self.instruction_status_owned(&scope, policy).await?;
                status.work_scope().expect("admitted status").admit_extra(
                    policy,
                    IngressClass::Data,
                    AllocationPlan::checked("instruction read path", &[self.0.path.len()])?,
                )?;
                let request = status.map(|status| {
                    RequestFrame::ReadAgentFile(instruction_read(
                        std::borrow::Cow::Owned(status),
                        self.0.path.clone(),
                    ))
                });
                let response = self.instruction_exchange_owned(request, policy).await?;
                let checked = scope
                    .initialize_owned(|| async {
                        let ResponseFrame::ReadAgentFile(file) = &*response else {
                            return Err(AdapterError::unexpected_reply(
                                "retained instructions read",
                            ));
                        };
                        if !crate::managed_context_relocation_policy::instruction_path(&file.path, &self.0.path) {
                            return Err(instruction_mismatch());
                        }
                        if !crate::managed_context_relocation_policy::file_read_bound(file.size_bytes, file.content_base64.len())
                        {
                            return Err(AdapterError::Rejected(text(
                                "file response exceeds its size limit",
                            )));
                        }
                        Ok(())
                    })
                    .resolve_admitted_result(policy, IngressClass::Data)
                    .await?;
                drop(checked);
                let ResponseFrame::ReadAgentFile(file) = &*response else {
                    unreachable!("validated file response")
                };
                verify_instructions(file, expected, policy).await
            },
        )
    }

    // formal: blocked — Keep the actual runtime status and its original owner after checking identity and readiness. | Counted provider read and Wire fields | Preserve the original status validation and checked readiness before moving it with the source owner. | hosted::live::managed_context::instructions_admission::tests::instruction_confirmation_preserves_validation_and_owned_failures
    pub(super) async fn instruction_status_owned(
        &self,
        scope: &IngressWorkScope,
        policy: &IngressOwnershipPolicy,
    ) -> Result<OwnedWork<RuntimeStatus>, AdmittedError> {
        let request =
            scope.initialize_owned(|| RequestFrame::RuntimeStatus(self.0.identity.clone()));
        let response = self.instruction_exchange_owned(request, policy).await?;
        scope
            .initialize_owned(|| async {
                let ResponseFrame::RuntimeStatus(status) = &*response else {
                    return Err(AdapterError::unexpected_reply("managed context runtime"));
                };
                status.validate_for(&self.0.identity)?;
                if !crate::hosted_managed_context_policy::managed_status_ready(
                    true,
                    status.agent_filesystem,
                    status.credential_ready,
                    status.restore_pending,
                ) {
                    return Err(AdapterError::Unsupported(text(
                        "runtime is not ready for managed context refresh",
                    )));
                }
                Ok(())
            })
            .resolve_admitted_result(policy, IngressClass::Data)
            .await?;
        Ok(response.map(|response| match response {
            ResponseFrame::RuntimeStatus(status) => status,
            _ => unreachable!("validated runtime status"),
        }))
    }

    // formal: blocked — Correlate the actual success or failure tag before returning or formatting it. | Counted provider operation and native diagnostics | Apply instruction_reply_route to the actual response tag before admitting original failure formatting or retaining the reply. | hosted::live::managed_context::instructions_admission::tests::instruction_confirmation_preserves_validation_and_owned_failures
    pub(super) async fn instruction_exchange_owned(
        &self,
        request: OwnedWork<RequestFrame>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<OwnedWork<ResponseFrame>, AdmittedError> {
        let expected = request.operation();
        let operation = self
            .0
            .backend
            .exchange_admitted(&self.0.handle, request, policy)?;
        let response = complete_owned(
            Ok(operation),
            |source| source.belongs_to(policy),
            |value| value.belongs_to(policy),
            || {
                AdmissionRefusal::InvalidPlan {
                    phase: "instruction source ownership",
                }
                .into()
            },
            || {
                AdmissionRefusal::InvalidPlan {
                    phase: "instruction response ownership",
                }
                .into()
            },
        )
        .await?;
        let observation = match &*response {
            ResponseFrame::Failure(failure) => InstructionReplyObservation::Failure(failure.operation),
            frame => InstructionReplyObservation::Frame(crate::hosted_exchange::received_operation(frame)),
        };
        match instruction_reply_route(expected, observation) {
            InstructionReplyRoute::Failure => {
                let ResponseFrame::Failure(failure) = &*response else {
                    unreachable!("qualified instruction failure")
                };
                // failure_error formats code + separator + detail. String's
                // geometric growth overlaps old and new allocations, bounded
                // by three times the final length plus its
                // minimum allocation, alongside the still-owned wire fields.
                let plan = AllocationPlan::checked(
                    "instruction wire failure",
                    &[
                        failure.code.len(),
                        failure.code.len(),
                        failure.code.len(),
                        failure.detail.len(),
                        failure.detail.len(),
                        failure.detail.len(),
                        6 + 8,
                    ],
                )?;
                response
                    .work_scope()
                    .expect("admitted response")
                    .admit_extra(policy, IngressClass::Data, plan)?;
                return response
                    .map(|response| async move {
                        let ResponseFrame::Failure(failure) = response else {
                            unreachable!()
                        };
                        Err(super::super::reply::failure_error(failure))
                    })
                    .resolve_admitted_result(policy, IngressClass::Data)
                    .await;
            }
            InstructionReplyRoute::Unexpected => response
                .map(|_| async { Err(AdapterError::unexpected_reply("managed context")) })
                .resolve_admitted_result(policy, IngressClass::Data)
                .await,
            InstructionReplyRoute::Continue => Ok(response),
        }
    }
}

// formal: blocked — Verify the original read bytes under the checked decode allowance. | Base64, SHA-256 and counted memory | Admit the checked decode capacity before decoding and compare against the exact retained content. | hosted::live::managed_context::instructions_admission::tests::instruction_decode_admits_peak_overlap_and_refuses_before_decoding
async fn verify_instructions(
    file: &crate::AgentFileReadReceipt,
    expected: &str,
    policy: &IngressOwnershipPolicy,
) -> Result<OwnedWork<()>, AdmittedError> {
    // base64 0.22 reserves three bytes per complete/partial quartet.
    // Digest formatting can overlap successive 32/64-byte buffers;
    // three digest lengths also cover its allocation growth.
    let decode = IngressWorkScope::new(
        policy.admit(
            IngressClass::Transformation,
            AllocationPlan::checked(
                "instruction file verification",
                &[
                    instruction_decode_capacity(file.content_base64.len()),
                    3 * 64,
                    "runtime returned invalid file encoding"
                        .len()
                        .max("runtime returned an invalid file digest".len())
                        .max("file response exceeds its size limit".len()),
                    sizing::shared_owner_bytes::<()>(),
                ],
            )?,
        )?,
    );
    decode
        .initialize_owned(|| async {
            if !instruction_bytes_match(file, expected)? {
                return Err(instruction_mismatch());
            }
            Ok(())
        })
        .resolve_admitted_result(policy, IngressClass::Transformation)
        .await
}

// formal: no decision — Construct the original fixed instruction identity refusal.
fn instruction_mismatch() -> AdapterError {
    AdapterError::OperationIdentityConflict(text(
        "retained instructions do not match the pending settings operation",
    ))
}

#[cfg(test)]
#[path = "instructions_admission_tests.rs"]
pub(in crate::hosted::live) mod tests;
