use super::*;
use crate::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy,
};
use crate::managed_context_admitted_transport::complete_owned;

impl HostedContextRefresh {
    // formal: blocked — Emit the digest only for the original retained ready status. | Counted owner, provider status and SHA-256 | Keep the original status admission, session, sequence and exact retained owner. | hosted::live::managed_context::receipt_admission::tests::source_receipt_keeps_storage_and_rejects_stale_or_unready_status
    pub(in crate::hosted::live) fn readiness_receipt_admitted<'a>(
        &'a self,
        session: &'a str,
        sequence: u64,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'a, Option<String>>, AdmittedError> {
        self.require_owner(policy)?;
        let owned_policy = policy.clone();
        AdmittedOperation::from_owned(
            policy,
            IngressClass::Data,
            // receipt() streams borrowed fields into one fixed digest.
            AllocationPlan::checked("managed context receipt", &[64])?,
            move |scope| async move {
                let status = self.ready_status_admitted(&owned_policy)?.await?;
                Ok(scope.initialize_owned(|| {
                    status
                        .as_ref()
                        .map(|status| self.receipt(status, session, sequence))
                }))
            },
        )
    }

    // formal: blocked — Accept only the original owned typed RuntimeStatus that proves the requested runtime readiness. | Counted provider response and Wire variant | Compare the actual RuntimeStatus to the held identity and move the same original observation with its owner. | hosted::live::managed_context::receipt_admission::tests::source_receipt_keeps_storage_and_rejects_stale_or_unready_status
    pub(super) fn ready_status_admitted(
        &self,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'_, Option<RuntimeStatus>>, AdmittedError> {
        self.require_owner(policy)?;
        let owned_policy = policy.clone();
        AdmittedOperation::from_owned(
            policy,
            IngressClass::Data,
            AllocationPlan::checked(
                "managed context status request",
                &[
                    self.0.identity.sandbox_id.len(),
                    self.0.identity.home_identity.len(),
                    // RuntimeStatus::validate_for can construct either fixed
                    // diagnostic. Successful validation does not allocate.
                    "runtime status identity is invalid"
                        .len()
                        .max("runtime status does not prove the requested identity".len()),
                ],
            )?,
            move |scope| async move {
                let request =
                    scope.initialize_owned(|| RequestFrame::RuntimeStatus(self.0.identity.clone()));
                let operation =
                    self.0
                        .backend
                        .exchange_admitted(&self.0.handle, request, &owned_policy)?;
                let response = complete_owned(
                    Ok(operation),
                    |source| source.belongs_to(&owned_policy),
                    |value| value.belongs_to(&owned_policy),
                    || {
                        AdmissionRefusal::InvalidPlan {
                            phase: "context status source ownership",
                        }
                        .into()
                    },
                    || {
                        AdmissionRefusal::InvalidPlan {
                            phase: "context status result ownership",
                        }
                        .into()
                    },
                )
                .await?;
                let ready = match &*response {
                    ResponseFrame::RuntimeStatus(status) => {
                        crate::managed_context_status::ready_status(
                            status,
                            &self.0.identity,
                        )
                    }
                    _ => false,
                };
                // Move the validated status with its original source owner;
                // comparing two observations never needs an identity copy.
                Ok(response.map(|response| match response {
                    ResponseFrame::RuntimeStatus(status) if ready => Some(status),
                    _ => None,
                }))
            },
        )
    }
}

#[cfg(test)]
#[path = "receipt_admission_tests.rs"]
pub(in crate::hosted::live) mod tests;
