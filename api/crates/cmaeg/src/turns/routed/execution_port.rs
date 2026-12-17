use super::{model::*, BindingPreparation, PreparationIntent, PreparationReceipt};
use crate::{
    channels::resolver::ResolvedChannel,
    ingress::routing_store::{AdmittedPlan, StoredTarget},
};
use cmaeg_core::channel::{ProviderBinding, Secret};
use futures_util::future::BoxFuture;

/// A direct, awaited transport: it must not spawn a detached start or re-render
/// any frozen field. Exact-body idempotency is opt-in only after provider proof.
pub trait ExecutionPort: Send + Sync {
    fn support(&self, binding: &ProviderBinding) -> RecoverySupport;
    /// Preparation may read/render, but must never start a provider turn.
    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>>;
    fn inspect_binding<'a>(
        &'a self,
        _plan: &'a AdmittedPlan,
        _target: &'a StoredTarget,
        _current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<BindingPreparation, ExecutionError>> {
        Box::pin(async { Err(ExecutionError::Unsupported) })
    }
    fn reserve_binding<'a>(
        &'a self,
        _target: &'a StoredTarget,
        _current: &'a ResolvedChannel,
        _intent: &'a PreparationIntent,
    ) -> BoxFuture<'a, Result<PreparationReceipt, ExecutionError>> {
        Box::pin(async { Err(ExecutionError::Unsupported) })
    }
    fn prepare_at_generation<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
        generation: Option<u64>,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        if generation.is_some() {
            Box::pin(async { Err(ExecutionError::Unsupported) })
        } else {
            self.prepare(plan, target, current)
        }
    }
    fn prepare_outcome_at_generation<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
        generation: Option<u64>,
    ) -> BoxFuture<'a, Result<PrepareOutcome<Box<FrozenTurn>>, ExecutionError>> {
        Box::pin(async move {
            self.prepare_at_generation(plan, target, current, generation)
                .await
                .map(Box::new)
                .map(PrepareOutcome::Ready)
        })
    }
    fn inspect_binding_outcome<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<PrepareOutcome<BindingPreparation>, ExecutionError>> {
        Box::pin(async move {
            self.inspect_binding(plan, target, current)
                .await
                .map(PrepareOutcome::Ready)
        })
    }
    fn reserve_binding_outcome<'a>(
        &'a self,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
        intent: &'a PreparationIntent,
    ) -> BoxFuture<'a, Result<PrepareOutcome<PreparationReceipt>, ExecutionError>> {
        Box::pin(async move {
            self.reserve_binding(target, current, intent)
                .await
                .map(PrepareOutcome::Ready)
        })
    }
    fn start<'a>(
        &'a self,
        body: &'a FrozenTurn,
        binding: &'a ProviderBinding,
        credential: &'a Secret,
    ) -> BoxFuture<'a, StartResult>;
    /// Invoke the observer when submission begins, after any transport preflight.
    fn start_observed<'a>(
        &'a self,
        body: &'a FrozenTurn,
        binding: &'a ProviderBinding,
        credential: &'a Secret,
        _timing: Option<crate::telemetry::timing::IngressTiming>,
        on_submit: Option<Box<dyn FnOnce() + Send + 'a>>,
    ) -> BoxFuture<'a, StartResult> {
        Box::pin(async move {
            if let Some(on_submit) = on_submit {
                on_submit();
            }
            self.start(body, binding, credential).await
        })
    }
    /// Select without effects; Work is polled only after immutable body publication.
    /// Failure must prevent the original provider POST; a wake-up never grants
    /// permission to replay that original request.
    fn prepare_continuations<'a>(
        &'a self,
        _plan: &'a AdmittedPlan,
        _target: &'a StoredTarget,
        _body: &'a FrozenTurn,
    ) -> ContinuationPreparation<'a> {
        ContinuationPreparation::NoWork
    }
}

/// An authoritative refusal during preparation prevents any provider submission.
pub enum PrepareOutcome<T> {
    Ready(T),
    Refused { code: String },
}

/// Whether this exact frozen body requires separately durable work before submission.
pub enum ContinuationPreparation<'a> {
    NoWork,
    Work(BoxFuture<'a, Result<(), ExecutionError>>),
}

pub enum StartResult {
    Accepted {
        response_id: String,
    },
    /// Proved no work was accepted, so the exact request can be retried.
    NotAccepted,
    NotAcceptedWithCode {
        code: String,
        retry_after: Option<std::time::Duration>,
    },
    /// A terminal rejection proved by the provider, never a network/5xx guess.
    Rejected {
        code: String,
    },
    Unknown,
}
