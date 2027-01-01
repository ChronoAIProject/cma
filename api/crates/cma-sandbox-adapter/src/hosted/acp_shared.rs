//! Shared container allocation custody; payload growth has its own admission.

use std::{ops::Deref, sync::Arc};
use super::acp_shared_policy::{shared_owner_belongs, shared_owner_same};
#[cfg(any(test, feature = "test-support"))]
use super::acp_shared_policy::shared_owner_bytes;

use cma_sandbox_contract::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

/// Existing admitted storage must retain its own allocation and policy.
pub trait SharedAdmission<T: ?Sized>: Deref<Target = T> + Clone {
    type Policy;
    type Error;

    fn reserve_shared(value: T, policy: &Self::Policy, phase: &'static str) -> Result<Self, Self::Error>
    where T: Sized;
    fn belongs_to_policy(&self, policy: &Self::Policy) -> bool;
    fn same_owner(&self, other: &Self) -> bool;
    fn admitted_bytes(&self) -> usize;
}

impl<T: ?Sized> SharedAdmission<T> for SharedOwned<T> {
    type Policy = IngressOwnershipPolicy;
    type Error = AdmissionRefusal;

    // formal: blocked — Reserve the original outer allocation before installing its actual owner. | Ingress ownership and admission allocation | Keep the original data class, phase and exact shared allocation size. | acp_shared_policy::actual_shared_owner_routes_and_preserves_reference_identity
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

pub enum Shared<T: ?Sized, A> {
    Legacy(Arc<T>),
    Admitted(A),
}

impl<T, A: SharedAdmission<T>> Shared<T, A> {
    // formal: blocked — Preserve allocation admission before construction in the admitted route. | Provider-specific admitted storage and Arc allocation | Use the original supplied policy and phase, or legacy ownership when no policy exists. | acp_shared_policy::actual_shared_owner_routes_and_preserves_reference_identity
    pub fn new(value: T, policy: Option<&A::Policy>, phase: &'static str) -> Result<Self, A::Error> {
        match policy {
            Some(policy) => A::reserve_shared(value, policy, phase).map(Self::Admitted),
            None => Ok(Self::Legacy(Arc::new(value))),
        }
    }

    /// Read-only allocation receipt used by the original retained-owner fixtures.
    // formal: blocked — Read only the original admitted allocation amount. | Admitted allocation receipt | Supply the actual variant and requested amount to the checked rule. | acp_shared_policy::actual_shared_owner_routes_and_preserves_reference_identity
    #[cfg(any(test, feature = "test-support"))]
    pub fn requested_bytes(&self) -> usize {
        match self {
            Self::Legacy(_) => shared_owner_bytes(false, 0),
            Self::Admitted(value) => shared_owner_bytes(true, value.admitted_bytes()),
        }
    }
}

impl<T: ?Sized, A: SharedAdmission<T>> Shared<T, A> {
    // formal: blocked — Require the original owned allocation policy. | Typed admitted ownership | Forward the exact policy membership observation to the checked rule. | acp_shared_policy::actual_shared_owner_routes_and_preserves_reference_identity
    pub fn belongs_to(&self, policy: &A::Policy) -> bool {
        match self {
            Self::Legacy(_) => shared_owner_belongs(false, None),
            Self::Admitted(value) => shared_owner_belongs(true, Some(value.belongs_to_policy(policy))),
        }
    }

    // formal: blocked — Compare only original compatible shared owners. | Arc and typed admitted pointer identity | Forward the actual variant and pointer observation to the checked rule. | acp_shared_policy::actual_shared_owner_routes_and_preserves_reference_identity
    pub fn ptr_eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Legacy(left), Self::Legacy(right)) =>
                shared_owner_same(false, false, Some(Arc::ptr_eq(left, right))),
            (Self::Admitted(left), Self::Admitted(right)) =>
                shared_owner_same(true, true, Some(left.same_owner(right))),
            (Self::Legacy(_), Self::Admitted(_)) => shared_owner_same(false, true, None),
            (Self::Admitted(_), Self::Legacy(_)) => shared_owner_same(true, false, None),
        }
    }
}

impl<T: ?Sized, A: Clone> Clone for Shared<T, A> {
    // formal: no decision — Clone the original owner of the unchanged variant.
    fn clone(&self) -> Self {
        match self {
            Self::Legacy(value) => Self::Legacy(value.clone()),
            Self::Admitted(value) => Self::Admitted(value.clone()),
        }
    }
}

impl<T: ?Sized, A: Deref<Target = T>> Deref for Shared<T, A> {
    type Target = T;

    // formal: no decision — Borrow the original owner content without copying it.
    fn deref(&self) -> &T {
        match self {
            Self::Legacy(value) => value,
            Self::Admitted(value) => value,
        }
    }
}
