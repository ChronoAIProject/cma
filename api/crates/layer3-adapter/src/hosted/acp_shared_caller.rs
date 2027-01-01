use cma_sandbox_adapter::hosted_acp_shared::{self, SharedAdmission};
#[cfg(test)]
use std::sync::Arc;
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

pub(in crate::hosted) type Shared<T> = hosted_acp_shared::Shared<T, SharedOwned<T>>;

impl<T: ?Sized> SharedAdmission<T> for SharedOwned<T> {
    type Policy = IngressOwnershipPolicy;
    type Error = AdmissionRefusal;

    // formal: blocked — Reserve the original outer allocation before installing its actual owner. | Ingress ownership and admission allocation | Keep the original data class, phase and exact shared allocation size. | hosted::acp::shared::tests::isolated_shared_container_lifetime_and_legacy_allocation_control
    fn reserve_shared(value: T, policy: &Self::Policy, phase: &'static str) -> Result<Self, Self::Error>
    where T: Sized {
        Ok(policy
            .admit(
                IngressClass::Data,
                AllocationPlan::checked(phase, &[sizing::shared_owner_bytes::<T>()])?,
            )?
            .initialize(|| value))
    }

    // formal: no decision — Forward the original admitted policy membership.
    fn belongs_to_policy(&self, policy: &Self::Policy) -> bool {
        self.belongs_to(policy)
    }

    // formal: no decision — Forward the original admitted owner pointer.
    fn same_owner(&self, other: &Self) -> bool {
        self.ptr_eq(other)
    }

    // formal: no decision — Read the original admission receipt size.
    fn admitted_bytes(&self) -> usize {
        self.requested_bytes()
    }
}

#[cfg(test)]
#[path = "acp_shared_tests.rs"]
mod tests;
