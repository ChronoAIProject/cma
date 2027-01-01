use cma_sandbox_adapter::hosted_acp_mutex::{self, MutexBackingAdmission};
use crate::ingress_budget::{
    AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, ReservationBundle,
};

pub(in crate::hosted) type BridgeMutex<T> = hosted_acp_mutex::BridgeMutex<T, ReservationBundle>;

impl MutexBackingAdmission for ReservationBundle {
    type Policy = IngressOwnershipPolicy;
    type Error = AdmissionRefusal;

    // formal: blocked — Admit the exact original mutex backing bytes. | Ingress ownership | Keep the original data class, phase and platform allowance. | hosted::acp::mutex::tests::isolated_mutex_backing_is_admitted_before_first_unlock_and_freed_before_release
    fn reserve_backing(policy: &Self::Policy, bytes: usize) -> Result<Self, Self::Error> {
        policy.admit(IngressClass::Data, AllocationPlan::checked("bridge mutex backing", &[bytes])?)
    }

    // formal: no decision — Forward the original fixed unsupported-layout refusal.
    fn unsupported_layout() -> Self::Error {
        AdmissionRefusal::InvalidPlan { phase: "unsupported bridge mutex layout" }
    }
}

#[cfg(test)]
#[path = "acp_mutex_tests.rs"]
mod tests;
