//! Allocation custody; these envelopes confer no runtime or durable authority.

use std::{fmt, ops::Deref, sync::Arc};

use super::custody_rules::{
    attach_result_scope, exact_custody_domain, required_custody, retained_custody_action,
    Attachments, Retention,
};
use super::{
    custody::{same_custody_address, SharedCustody}, failure::{initialized_reservation, reservation_result}, AdmissionRefusal,
    AggregateReservation,
    AllocationPlan, IngressBudget,
};

pub use crate::runtime_output::{AdmittedAckError, RuntimeOutputDelivery};

#[path = "extension.rs"]
mod extension;

/// Admission never waits, including when the caller already holds other owners.
pub struct ReservationBundle {
    extensions: extension::Extensions,
    reservation: AggregateReservation,
    phase: &'static str,
}

impl ReservationBundle {
    // formal: core — Observe the exact original root and any required attached owner in the existing order. | ingress_budget::custody_rules::required_custody
    pub(super) fn belongs_to(&self, root: &IngressBudget) -> bool {
        let same_root = same_custody_address(
            Arc::as_ptr(self.reservation.root.semaphore()).addr(),
            Arc::as_ptr(&root.0).addr(),
        );
        let required_match = if same_root {
            root.3.as_ref().map(|expected| {
                self.reservation
                    .attachment
                    .as_ref()
                    .is_some_and(|actual| SharedCustody::ptr_eq(actual, expected))
            })
        } else {
            None
        };
        required_custody(same_root, required_match)
    }

    // formal: core — Observe the exact root and both slots without looking at attachments under a different root. | ingress_budget::custody_rules::exact_custody_domain
    pub(super) fn shares_custody_domain(&self, root: &IngressBudget) -> bool {
        let same_root = same_custody_address(
            Arc::as_ptr(self.reservation.root.semaphore()).addr(),
            Arc::as_ptr(&root.0).addr(),
        );
        let exact_attachment = same_root && match (&self.reservation.attachment, &root.3) {
            (None, None) => true,
            (Some(actual), Some(expected)) => SharedCustody::ptr_eq(actual, expected),
            _ => false,
        };
        exact_custody_domain(same_root, exact_attachment)
    }

    // formal: core — Compare the live root semaphore of each original reservation. | Tokio semaphore and Arc | Read both real semaphore addresses before comparing. | ingress_budget::custody::same_custody_address
    pub(super) fn shares_root(&self, other: &Self) -> bool {
        same_custody_address(
            Arc::as_ptr(self.reservation.root.semaphore()).addr(),
            Arc::as_ptr(other.reservation.root.semaphore()).addr(),
        )
    }

    // formal: core — Transfer only the live source slot selected by the exact original ownership rule. | ingress_budget::custody_rules::retained_custody_action
    pub(super) fn retain_attachment_from(&mut self, source: &Self) -> bool {
        let same_root = self.shares_root(source);
        let slots = if same_root {
            match (&self.reservation.attachment, &source.reservation.attachment) {
                (Some(target), Some(source)) => Attachments::Both {
                    same: SharedCustody::ptr_eq(target, source),
                },
                (None, _) => Attachments::TargetMissing,
                (Some(_), None) => Attachments::SourceMissing,
            }
        } else {
            // The rule ignores attachment observations under a foreign root.
            Attachments::SourceMissing
        };
        match retained_custody_action(same_root, slots) {
            Retention::Refuse => false,
            Retention::Keep => true,
            Retention::Copy => {
                self.reservation.attachment = source.reservation.attachment.clone();
                true
            }
        }
    }

    // formal: core — Convert the original admission refusal after emitting its debug event. | tracing | Convert errors only after the original admission returns. | ingress_budget::failure::reservation_result
    pub(super) fn try_acquire(budget: &IngressBudget, plan: AllocationPlan) -> crate::Result<Self> {
        Self::try_admit(budget, plan).map_err(|refusal| {
            tracing::debug!(phase = plan.phase(), "ingress allocation admission refused");
            refusal.into()
        })
    }

    // formal: core — Preserve the actual acquired reservation or its original capacity refusal. | Tokio semaphore | Observe acquisition before selecting its result. | ingress_budget::failure::reservation_result
    pub(super) fn try_admit(
        budget: &IngressBudget,
        plan: AllocationPlan,
    ) -> Result<Self, AdmissionRefusal> {
        let reservation = reservation_result(
            budget.try_reserve(plan.requested_bytes()),
            AdmissionRefusal::AtCapacity { phase: plan.phase() },
        )?;
        Ok(Self {
            extensions: extension::Extensions::default(),
            reservation,
            phase: plan.phase(),
        })
    }

    // formal: core — Report the exact held root and published extension permits. | Tokio semaphore and atomic extension count | Every term retains disjoint permits on the same root, so their sum is representable. | ingress_budget::sizing_rules::shared_owner_capacity
    pub fn requested_bytes(&self) -> usize {
        super::sizing_rules::shared_owner_capacity(
            self.reservation.root.num_permits(),
            self.extensions.requested_bytes(),
        )
    }

    // formal: core — Check the original root and any required attachment before requesting extension permits. | Tokio semaphore | Return the original ownership refusal before touching extension storage. | ingress_budget::custody_rules::required_custody
    pub(super) fn admit_extra(
        &self,
        policy: &super::IngressOwnershipPolicy,
        class: super::IngressClass,
        plan: AllocationPlan,
    ) -> Result<(), AdmissionRefusal> {
        if !self.belongs_to(&policy.root) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "extended allocation ownership",
            });
        }
        self.extensions.admit(policy, class, plan)
    }

    /// Transfer a proven sub-plan without briefly returning its capacity.
    // formal: core — Forward the actual split reservation and translate its exact refusal. | ingress_budget::failure::reservation_result
    pub fn split(&mut self, plan: AllocationPlan) -> crate::Result<Self> {
        self.split_admitted(plan).map_err(Into::into)
    }

    // formal: core — Preserve the actual split reservation or the original invalid-plan refusal. | Tokio semaphore | Observe the result after the original ordered permit split. | ingress_budget::failure::reservation_result
    pub fn split_admitted(&mut self, plan: AllocationPlan) -> Result<Self, AdmissionRefusal> {
        let reservation = reservation_result(
            self.reservation.split(plan.requested_bytes()),
            AdmissionRefusal::InvalidPlan { phase: plan.phase() },
        )?;
        Ok(Self {
            extensions: extension::Extensions::default(),
            reservation,
            phase: plan.phase(),
        })
    }

    /// The closure executes only after admission. Its output has no unowned exit.
    // formal: no decision — Allocate the caller's value once and retain the original reservation.
    pub fn initialize<T>(self, initialize: impl FnOnce() -> T) -> SharedOwned<T> {
        SharedOwned {
            value: Arc::new(initialize()),
            storage: SharedCustody::new(self),
        }
    }

    /// Admit the larger success/error owner layout and all initialization scratch.
    /// Either returned branch retains the original reservation without reacquiring.
    // formal: core — Retain the original reservation with the actual initializer result in both branches. | std::sync::Arc | Check the original result and reservation before allocating its owner. | ingress_budget::custody_rules::attach_result_scope
    pub fn try_initialize<T, E>(
        self,
        initialize: impl FnOnce() -> Result<T, E>,
    ) -> Result<SharedOwned<T>, SharedOwned<E>> {
        match attach_result_scope(initialize(), Some(self)) {
            Ok((value, reservation)) => Ok(reservation
                .expect("the initialized value retains its reservation")
                .initialize(|| value)),
            Err((error, reservation)) => Err(reservation
                .expect("the initialized error retains its reservation")
                .initialize(|| error)),
        }
    }

    /// Only this concrete, allocation-free failure may leave without an owner.
    /// Partial initialization must free its storage before returning the refusal.
    // formal: core — Return the exact static refusal or initialize in the original reservation. | std::sync::Arc | Run the original initializer once before selecting the outcome. | ingress_budget::failure::initialized_reservation
    pub fn try_initialize_static<T>(
        self,
        initialize: impl FnOnce() -> Result<T, AdmissionRefusal>,
    ) -> Result<SharedOwned<T>, AdmissionRefusal> {
        initialized_reservation(initialize(), self)
            .map(|(value, reservation)| reservation.initialize(|| value))
    }
}

impl fmt::Debug for ReservationBundle {
    // formal: core — Write the original phase and exact held permit sum. | std::fmt::Debug | Format the same phase and the current reserved bytes. | ingress_budget::sizing_rules::shared_owner_capacity
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReservationBundle")
            .field("phase", &self.phase)
            .field("requested_bytes", &self.requested_bytes())
            .finish()
    }
}

/// Clones share physical storage. No mutable borrow or unowned extraction exists.
pub struct SharedOwned<T: ?Sized> {
    // Drop payload storage first. Custody then frees its own Arc backing before
    // releasing the extracted reservation, including during racing final drops.
    pub(super) value: Arc<T>,
    pub(super) storage: SharedCustody<ReservationBundle>,
}

/// A source already allocated with a typed view of its original value.
pub trait IngressSource<T: ?Sized>: Send + Sync {
    fn source(&self) -> &T;
}

impl<T> SharedOwned<T> {
    /// Erase the payload type in place while retaining its original reservation.
    // formal: no decision — Unsizing retains the same Arc and original custody.
    pub fn erase_source<View: ?Sized>(self) -> SharedOwned<dyn IngressSource<View>>
    where
        T: IngressSource<View> + 'static,
    {
        SharedOwned {
            value: self.value,
            storage: self.storage,
        }
    }
}

impl<T: ?Sized> SharedOwned<T> {
    /// Check the root and any attachment required by the receiving policy.
    // formal: core — Compare the receiving policy against the original reservation and any required attachment. | ingress_budget::custody_rules::required_custody
    pub fn belongs_to(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        self.storage.belongs_to(&policy.root)
    }

    /// Independent copies must retain the same root and optional attachment.
    /// A process policy cannot replace an attached source's lifetime owner.
    // formal: core — Compare the exact root and optional attachment of the original reservation. | ingress_budget::custody_rules::exact_custody_domain
    pub fn shares_custody_domain(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        self.storage.shares_custody_domain(&policy.root)
    }

    // formal: no decision — Read the held bytes from the original storage owner.
    pub fn requested_bytes(&self) -> usize {
        self.storage.requested_bytes()
    }
    // formal: core — Compare the data addresses of the actual retained payload owners. | std::sync::Arc | Use the data address for both carriers, including unsized payloads. | ingress_budget::custody::same_custody_address
    pub fn ptr_eq(&self, other: &Self) -> bool {
        same_custody_address(
            Arc::as_ptr(&self.value).addr(),
            Arc::as_ptr(&other.value).addr(),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Read the actual strong count for the original allocation fixture.
    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.value)
    }
}

impl<T: ?Sized> Clone for SharedOwned<T> {
    // formal: no decision — Clone the original payload Arc and original custody owner.
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            storage: self.storage.clone(),
        }
    }
}

impl<T: ?Sized> Deref for SharedOwned<T> {
    type Target = T;
    // formal: no decision — Borrow the payload from the original live Arc.
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: fmt::Debug + ?Sized> fmt::Debug for SharedOwned<T> {
    // formal: no decision — Delegate formatting to the original counted payload.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.value.fmt(f)
    }
}

/// Transport-specific payloads remain inseparable from their pre-admitted owner.
pub type AdmittedFrame<T> = SharedOwned<T>;

/// Pinned codecs implement this port; post-read wrapping is not admission proof.
/// Errors also require pre-admission and custody, including failures produced
/// during readiness, send, flush and close without an initiating caller scope.
pub trait AdmittedSocket<T>:
    futures_util::Stream<Item = Result<AdmittedFrame<T>, super::AdmittedError>>
    + futures_util::Sink<AdmittedFrame<T>, Error = super::AdmittedError>
    + Unpin
    + Send
{
}

impl<T, S> AdmittedSocket<T> for S where
    S: futures_util::Stream<Item = Result<AdmittedFrame<T>, super::AdmittedError>>
        + futures_util::Sink<AdmittedFrame<T>, Error = super::AdmittedError>
        + Unpin
        + Send
{
}

#[cfg(test)]
#[path = "ownership_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "custody_tests.rs"]
mod custody_tests;

#[cfg(test)]
#[path = "initialization_tests.rs"]
mod initialization_tests;
