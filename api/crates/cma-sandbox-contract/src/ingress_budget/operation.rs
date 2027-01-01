//! Admission before constructing an erased source future and its working data.

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use super::{
    failure::source_result_custody, sizing, AdmittedError, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, IngressWorkScope,
    OwnedWork,
};

/// A source port returns this synchronously, so an unsupported implementation
/// can refuse before constructing a boxed async-trait future. This owns future
/// storage, not executor task storage or authority to perform an operation.
pub struct AdmittedOperation<'a, T> {
    future: Pin<Box<dyn Future<Output = Result<OwnedWork<T>, AdmittedError>> + Send + 'a>>,
    // The box must be freed before its allowance; a guard inside the future
    // alone would drop before the executor freed that future's allocation.
    storage: IngressWorkScope,
}

impl<'a, T: Send + 'a> AdmittedOperation<'a, T> {
    /// `working` covers every source allocation, decode/working overlap and
    /// returned payload. This adds the compiler's exact future layout and scope
    /// owner before boxing. The initializer is invoked only on the first poll;
    /// any allocations it performs must already fit in `working`.
    // formal: core — Charge the additional source future and scope owner before reserving and wrapping the original initializer. | Future and counted storage | Hand the original plan and deferred initializer to the checked allocator. | ingress_budget::sizing_rules::source_operation_storage
    pub fn new<F, I>(
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
        working: AllocationPlan,
        initialize: I,
    ) -> Result<Self, AdmittedError>
    where
        F: Future<Output = crate::Result<T>> + Send + 'a,
        I: FnOnce(IngressWorkScope) -> F + Send + 'a,
    {
        let owned_policy = policy.clone();
        let build = move |scope: IngressWorkScope| async move {
            scope
                .initialize_owned(|| initialize(scope.clone()))
                .resolve_admitted_result(&owned_policy, class)
                .await
        };
        Self::allocate(policy, class, working, build)
    }

    /// Compose admitted producers without copying their payload or erasing
    /// error custody. Each returned value/error must own its complete lifetime;
    /// temporary work and the future box remain charged to this operation.
    /// This does not install a legacy diagnostic context: legacy calls must use
    /// `new` or `resolve_admitted_result` with their own complete working plan.
    // formal: core — Return the original source result only if its selected owner belongs to the receiving policy. | Future and counted storage | Read the actual owner from the selected result branch after awaiting the original Future. | ingress_budget::failure::source_result_custody
    pub fn from_owned<F, I>(
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
        working: AllocationPlan,
        initialize: I,
    ) -> Result<Self, AdmittedError>
    where
        F: Future<Output = Result<OwnedWork<T>, AdmittedError>> + Send + 'a,
        I: FnOnce(IngressWorkScope) -> F + Send + 'a,
    {
        let owned_policy = policy.clone();
        Self::allocate(policy, class, working, move |scope| async move {
            let result = initialize(scope).await;
            let observed = match &result {
                Ok(value) => Ok(value.belongs_to(&owned_policy)),
                Err(error) => Err(error.belongs_to(&owned_policy)),
            };
            source_result_custody(result, observed)?
        })
    }

    // formal: core — Admit the checked complete plan before calling or boxing the source. | std::boxed::Box and Tokio semaphore | Read the compiler future and owner layouts before reservation and construction. | ingress_budget::sizing_rules::source_operation_storage
    fn allocate<F>(
        policy: &IngressOwnershipPolicy,
        class: IngressClass,
        working: AllocationPlan,
        build: impl FnOnce(IngressWorkScope) -> F,
    ) -> Result<Self, AdmittedError>
    where
        F: Future<Output = Result<OwnedWork<T>, AdmittedError>> + Send + 'a,
    {
        let plan = working.checked_operation(
            future_bytes(&build),
            sizing::shared_owner_bytes::<()>(),
        )?;
        let storage = IngressWorkScope::new(policy.admit(class, plan)?);
        Ok(Self {
            future: Box::pin(build(storage.clone())),
            storage,
        })
    }
}

impl<T> AdmittedOperation<'_, T> {
    // formal: core — Apply the original storage scope's required policy comparison. | ingress_budget::custody_rules::required_custody
    pub fn belongs_to(&self, policy: &IngressOwnershipPolicy) -> bool {
        self.storage.belongs_to(policy)
    }

    /// Compare the future storage's root and optional attachment before polling.
    /// Returned envelopes, payloads and dynamic errors need separate checks.
    // formal: core — Apply the original storage scope's exact custody comparison. | ingress_budget::custody_rules::exact_custody_domain
    pub fn shares_custody_domain(&self, policy: &IngressOwnershipPolicy) -> bool {
        self.storage.shares_custody_domain(policy)
    }

    // formal: no decision — Read the held byte count from the original operation storage.
    pub fn requested_bytes(&self) -> usize {
        self.storage.requested_bytes()
    }
}

impl<T> Future for AdmittedOperation<'_, T> {
    type Output = Result<OwnedWork<T>, AdmittedError>;

    // formal: no decision — Poll the original pinned future once with the same context.
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.future.as_mut().poll(cx)
    }
}

impl<T> std::fmt::Debug for AdmittedOperation<'_, T> {
    // formal: core — Format the existing operation and the original held byte count. | std::fmt | Read the exact held permit sum for the formatter. | ingress_budget::sizing_rules::shared_owner_capacity
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("AdmittedOperation")
            .field("requested_bytes", &self.requested_bytes())
            .finish_non_exhaustive()
    }
}

// formal: no decision — Read the layout of the original compiler-generated future.
fn future_bytes<F: Future>(_: &impl FnOnce(IngressWorkScope) -> F) -> usize {
    size_of::<F>()
}

#[cfg(test)]
#[path = "operation_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "operation_composition_tests.rs"]
mod composition_tests;
