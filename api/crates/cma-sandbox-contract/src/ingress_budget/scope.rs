//! Explicit custody for work that outlives its caller, never authorization.

use std::{future::Future, ops::Deref, sync::Arc};

use super::{
    custody::SharedCustody,
    custody_rules::{attach_result_scope, exact_scope_transfer, inherit_scope, scope_for_sharing},
    ReservationBundle,
};

#[cfg(test)]
mod owned_future {
    use super::*;

    mod tests;
}

tokio::task_local! {
    static CURRENT: IngressWorkScope;
}

#[derive(Clone, Debug)]
pub struct IngressWorkScope {
    storage: SharedCustody<ReservationBundle>,
}

impl IngressWorkScope {
    // formal: no decision — Initialize the payload once and retain its original scope.
    pub fn initialize_owned<T>(&self, initialize: impl FnOnce() -> T) -> OwnedWork<T> {
        OwnedWork {
            value: initialize(),
            scope: Some(self.clone()),
        }
    }
    // formal: no decision — Read the original active task-local scope.
    pub fn current() -> Option<Self> {
        CURRENT.try_with(Clone::clone).ok()
    }

    /// Include this Arc and every overlapping child/result in the admitted plan.
    // formal: no decision — Store the original reservation in its scope owner.
    pub fn new(storage: ReservationBundle) -> Self {
        Self {
            storage: SharedCustody::new(storage),
        }
    }

    // formal: no decision — Read the original scope's reserved bytes.
    pub fn requested_bytes(&self) -> usize {
        self.storage.requested_bytes()
    }

    /// Reserve an additional phase, including its custody node, before building
    /// its storage. Every scope/result clone retains it until final release.
    /// This never waits for capacity or a concurrent custody update.
    // formal: core — Admit an extension only through the original scope's required custody check. | ingress_budget::custody_rules::required_custody
    pub fn admit_extra(
        &self,
        policy: &super::IngressOwnershipPolicy,
        class: super::IngressClass,
        plan: super::AllocationPlan,
    ) -> Result<(), super::AdmissionRefusal> {
        self.storage.admit_extra(policy, class, plan)
    }

    // formal: core — Apply the required root and attachment rule to the original stored scope. | ingress_budget::custody_rules::required_custody
    pub fn belongs_to(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        self.storage.belongs_to(&policy.root)
    }

    /// Compare this scope's root and optional attachment exactly.
    /// Independently owned payloads require their own custody checks.
    // formal: core — Compare the original scope's exact root and attachment. | ingress_budget::custody_rules::exact_custody_domain
    pub fn shares_custody_domain(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        self.storage.shares_custody_domain(&policy.root)
    }

    /// The plan must include this payload, its Arc and all overlapping siblings.
    // formal: no decision — Allocate the supplied value once and retain the original scope.
    pub fn initialize<T>(&self, initialize: impl FnOnce() -> T) -> super::SharedOwned<T> {
        super::SharedOwned {
            value: Arc::new(initialize()),
            storage: self.storage.clone(),
        }
    }

    // formal: no decision — Await the original future under its scope and wrap the returned value in that scope.
    pub async fn run<F: Future>(&self, future: F) -> OwnedWork<F::Output> {
        let value = CURRENT.scope(self.clone(), future).await;
        OwnedWork {
            value,
            scope: Some(self.clone()),
        }
    }

    /// Transport operations return status only. Payloads must transfer into an
    /// admitted socket envelope before this scope ends, including on cancellation.
    // formal: no decision — Forward the original future and scope to Tokio and return its result.
    pub async fn run_io<F: Future<Output = crate::Result<()>>>(
        &self,
        future: F,
    ) -> crate::Result<()> {
        CURRENT.scope(self.clone(), future).await
    }

    /// Capture synchronously, before spawn. Tokio does not inherit task locals.
    /// A completed but unjoined task continues to own the returned envelope.
    // formal: core — Preserve the original optional scope and future. | Tokio task-local storage | Capture the scope once before returning the future, then run the checked branch. | ingress_budget::custody_rules::inherit_scope
    pub fn inherit_owned<F: Future>(future: F) -> impl Future<Output = OwnedWork<F::Output>> {
        let scope = CURRENT.try_with(Clone::clone).ok();
        async move {
            match inherit_scope(scope, future) {
                Ok((scope, future)) => scope.run(future).await,
                Err(future) => OwnedWork {
                    value: future.await,
                    scope: None,
                },
            }
        }
    }
}

impl<T, E> OwnedWork<Result<T, E>> {
    /// Both success and error payloads keep the allocation phase's custody.
    // formal: core — Route the original result and its optional scope together. | ingress_budget::custody_rules::attach_result_scope
    pub fn transpose(self) -> Result<OwnedWork<T>, OwnedWork<E>> {
        attach_result_scope(self.value, self.scope)
            .map(|(value, scope)| OwnedWork { value, scope })
            .map_err(|(value, scope)| OwnedWork { value, scope })
    }
}

/// Value precedes the guard both while running and in a completed JoinHandle.
#[derive(Debug)]
pub struct OwnedWork<T> {
    value: T,
    scope: Option<IngressWorkScope>,
}

impl OwnedWork<super::AdmittedError> {
    /// The error itself retains its source owner, independently of this scope.
    // formal: no decision — Return the same admitted error with its separate original owner.
    pub(crate) fn into_admitted_error(self) -> super::AdmittedError {
        self.value
    }
}

impl<T> OwnedWork<T> {
    /// Return into the exact active scope that already retains this storage.
    /// Callers must keep escaping results in that scope's owned envelope. A
    /// shared process root alone is not sufficient custody for this transfer.
    // formal: core — Observe both actual task-local owners and transfer only through the exact matching scope. | ingress_budget::custody_rules::exact_scope_transfer
    pub fn into_current(self) -> Result<T, Self> {
        let current = IngressWorkScope::current();
        let observed = match (&self.scope, &current) {
            (Some(owner), Some(receiver)) => {
                Some(SharedCustody::ptr_eq(&owner.storage, &receiver.storage))
            }
            (None, None) => Some(true),
            _ => None,
        };
        if exact_scope_transfer(observed) {
            Ok(self.value)
        } else {
            Err(self)
        }
    }

    // formal: no decision — Retain the exact original scope when present.
    pub fn work_scope(&self) -> Option<IngressWorkScope> {
        self.scope.clone()
    }

    /// Transfer a completed result to immutable sharing without releasing custody.
    /// Its admitted plan must include the payload Arc's layout.
    // formal: core — Preserve the original scope or report the exact sharing refusal. | ingress_budget::custody_rules::scope_for_sharing
    pub fn into_shared(self) -> crate::Result<super::SharedOwned<T>> {
        self.into_shared_admitted().map_err(Into::into)
    }

    // formal: core — Share the payload only in its original admitted scope. | std::sync::Arc | Transfer the actual optional scope before allocating the shared payload. | ingress_budget::custody_rules::scope_for_sharing
    pub fn into_shared_admitted(self) -> Result<super::SharedOwned<T>, super::AdmissionRefusal> {
        let scope = scope_for_sharing(self.scope)
            .map_err(|phase| super::AdmissionRefusal::InvalidPlan { phase })?;
        Ok(scope.initialize(|| self.value))
    }

    // formal: core — Only an admitted scope can satisfy the receiving policy. | ingress_budget::custody_rules::exact_scope_transfer
    pub fn belongs_to(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        exact_scope_transfer(
            self.scope
                .as_ref()
                .map(|scope| scope.storage.belongs_to(&policy.root)),
        )
    }

    /// Compare the envelope's root and optional attachment, not nested owners.
    /// A result without an admitted scope never has a matching custody domain.
    // formal: core — Accept only the actual admitted scope's exact custody domain. | ingress_budget::custody_rules::exact_scope_transfer
    pub fn shares_custody_domain(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        exact_scope_transfer(
            self.scope
                .as_ref()
                .map(|scope| scope.shares_custody_domain(policy)),
        )
    }

    /// Admit result retention separately before releasing transformation capacity.
    /// Failure drops the attempted result with its original custody still held.
    // formal: core — Forward the original reservation to the checked retention path. | ingress_budget::custody_rules::exact_scope_transfer
    pub fn retain(self, storage: ReservationBundle) -> crate::Result<Self> {
        self.retain_admitted(storage).map_err(Into::into)
    }

    // formal: core — Require the original scope and successful attachment transfer before replacing custody. | Counted reservation | Preserve the retained source owner until a valid target holds the payload. | ingress_budget::custody_rules::exact_scope_transfer
    pub fn retain_admitted(
        self,
        mut storage: ReservationBundle,
    ) -> Result<Self, super::AdmissionRefusal> {
        let retained = self
            .scope
            .as_ref()
            .map(|scope| storage.retain_attachment_from(&scope.storage));
        if !exact_scope_transfer(retained) {
            return Err(super::AdmissionRefusal::InvalidPlan {
                phase: "result retention ownership",
            });
        }
        let retained = Self {
            value: self.value,
            scope: Some(IngressWorkScope::new(storage)),
        };
        drop(self.scope);
        Ok(retained)
    }

    /// Transfers custody through a transformation, retaining the same work plan.
    /// Any new simultaneous allocation must already be covered by that plan.
    // formal: no decision — Forward the original value to the caller's transform once and retain its original scope.
    pub fn map<U>(self, transform: impl FnOnce(T) -> U) -> OwnedWork<U> {
        OwnedWork {
            value: transform(self.value),
            scope: self.scope,
        }
    }

    // formal: no decision — Report whether the original scope is present.
    pub fn is_admitted(&self) -> bool {
        self.scope.is_some()
    }
}

impl<F: Future> OwnedWork<F> {
    /// Resolve an owned async transformation without detaching its input or
    /// result. This carries allocation custody; it does not install task locals.
    // formal: no decision — Retain the original scope in the future mapper.
    pub fn resolve(self) -> impl Future<Output = OwnedWork<F::Output>> {
        let Self { value, scope } = self;
        super::map_owned(value, move |value| OwnedWork { value, scope })
    }
}

impl<T> Deref for OwnedWork<T> {
    type Target = T;
    // formal: no decision — Borrow the original scope-owned payload.
    fn deref(&self) -> &T {
        &self.value
    }
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "scope_transfer_tests.rs"]
mod transfer_tests;
