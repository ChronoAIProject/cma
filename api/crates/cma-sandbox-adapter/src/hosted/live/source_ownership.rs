//! Supply Hosted trait-object views to the original counted allocation.

use crate::ingress_budget::ownership::IngressSource;
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};
use crate::hosted_acp_shared::SharedAdmission;
use std::ops::Deref;

#[repr(transparent)]
pub(crate) struct HostedPayload<T>(pub(crate) T);

impl<T> Deref for HostedPayload<T> {
    type Target = T;

    // formal: no decision — Borrow the original payload.
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Send + Sync> IngressSource<T> for HostedPayload<T> {
    // formal: no decision — Borrow the original payload.
    fn source(&self) -> &T {
        &self.0
    }
}

macro_rules! hosted_source {
    ($($trait:path),+ $(,)?) => {$(
        impl<T: $trait + 'static> IngressSource<dyn $trait> for HostedPayload<T> {
            // formal: no decision — Borrow the original payload with its Hosted trait view.
            fn source(&self) -> &(dyn $trait + 'static) {
                &self.0
            }
        }
    )+};
}

hosted_source!(
    crate::hosted::live::HostedSubscriptionSource,
    crate::hosted::live::HostedBackend,
    crate::hosted::live::HostedAccessToolSource,
    crate::hosted::live::HostedProviderToolSource,
);

#[repr(transparent)]
pub(crate) struct HostedOwned<T: ?Sized>(SharedOwned<dyn IngressSource<T>>);

impl<T, View: ?Sized> From<SharedOwned<HostedPayload<T>>> for HostedOwned<View>
where
    HostedPayload<T>: IngressSource<View> + 'static,
{
    // formal: no decision — Carry the original reservation through source erasure.
    fn from(source: SharedOwned<HostedPayload<T>>) -> Self {
        Self(source.erase_source())
    }
}

impl<T: ?Sized> Clone for HostedOwned<T> {
    // formal: no decision — Clone the same counted source owner.
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> Deref for HostedOwned<T> {
    type Target = T;

    // formal: no decision — Borrow the payload through the original typed view.
    fn deref(&self) -> &T {
        self.0.source()
    }
}

impl<T: ?Sized> HostedOwned<T> {
    // formal: no decision — Check the same reservation against the supplied policy.
    pub(crate) fn belongs_to(&self, policy: &IngressOwnershipPolicy) -> bool {
        self.0.belongs_to(policy)
    }
}

impl<T: ?Sized + Send + Sync + 'static> SharedAdmission<T> for HostedOwned<T> {
    type Policy = IngressOwnershipPolicy;
    type Error = AdmissionRefusal;

    // formal: no decision — Admit the original payload layout before allocating its transparent wrapper.
    fn reserve_shared(
        value: T,
        policy: &Self::Policy,
        phase: &'static str,
    ) -> Result<Self, Self::Error>
    where
        T: Sized,
    {
        let storage = policy.admit(
            IngressClass::Data,
            AllocationPlan::checked(phase, &[sizing::shared_owner_bytes::<T>()])?,
        )?;
        Ok(storage.initialize(|| HostedPayload(value)).into())
    }

    // formal: no decision — Check the same reservation against the supplied policy.
    fn belongs_to_policy(&self, policy: &Self::Policy) -> bool {
        self.belongs_to(policy)
    }

    // formal: no decision — Compare the original counted owners.
    fn same_owner(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }

    // formal: no decision — Read the original admission receipt.
    fn admitted_bytes(&self) -> usize {
        self.0.requested_bytes()
    }
}
