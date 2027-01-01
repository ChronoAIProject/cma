//! Supply application Store and scoped receiver ports for retained Home recovery.

use super::super::fenced_timeout::OperationContext;
use super::super::SandboxWorker;
use super::support::{retained_scope_error, RetainedEffectError};
use crate::store::{receiver_incarnation::ReceiverIncarnationTarget, MongoSandboxStore};
use cma_operation_runner::fenced_timeout::revive::{resume_retained, RetainedRevivePort};
use cma_sandbox_ops::worker::lifecycle::{
    home_recovery as recovery,
    home_recovery_rules::{retained_scope_read, RetainedScopeRead},
};
pub(super) use cma_sandbox_ops::worker::lifecycle::{
    home_recovery::revive_receiver_identity, revive::retained_revive_successor,
};
use layer2_core::sandbox::{
    store::{SandboxStore, SandboxStoreError},
    Sandbox,
};
use layer3_adapter::{
    RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus, RuntimeTransitionAction,
};

impl SandboxWorker {
    // formal: core — Bind the original retained Revive Store read and provider. | cma_sandbox_ops::worker::lifecycle::revive_predecessor::prove_stopped_without_revive_launch
    pub(in crate::sandbox) async fn prove_stopped_without_revive_launch(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<
        Option<layer3_adapter::RetainedStartupPolicyPredecessor>,
        super::super::fenced_timeout::PhaseBError,
    > {
        cma_sandbox_ops::worker::lifecycle::revive_predecessor::prove_stopped_without_revive_launch(
            self.dependencies.adapter.as_ref(),
            &self.config.deployment_id,
            ctx,
            current,
            || store.read_revive_unlaunched_source(ctx),
        )
        .await
    }
}

struct ReviveEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a crate::store::MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
    source: recovery::ReviveSource,
}

impl RetainedRevivePort for ReviveEffects<'_> {
    type Target = layer3_adapter::RuntimeAdoptionRequest;
    type Dispatch = (String, String);
    type Launch = RuntimeProvisionRequest;
    type Permit = layer3_adapter::RuntimeTransitionPermit;
    type Receipt = (RuntimeHandle, RuntimeStatus);
    type Error = RetainedEffectError;

    // formal: core — Supply the original retained Revive port. | crate::sandbox::worker::revive_resume_replay_permit
    fn has_resume_permit(&self) -> Result<bool, Self::Error> {
        crate::sandbox::worker::revive_resume_replay_permit(self.ctx)
            .map(|permit| permit.is_some())
            .map_err(super::support::retained_scope_error)
    }

    // formal: core — Supply the original retained Revive port. | crate::sandbox::worker::stopped_sandbox_provider
    fn has_stopped_predecessor(&self) -> Result<bool, Self::Error> {
        crate::sandbox::worker::stopped_sandbox_provider(self.ctx)
            .map(|stopped| stopped.is_some())
            .map_err(super::support::retained_scope_error)
    }

    // formal: core — Supply the original retained Revive port. | MongoSandboxStore::read_revive_receiver_dispatch
    async fn dispatch(&self) -> Result<Option<Self::Dispatch>, Self::Error> {
        self.store
            .read_revive_receiver_dispatch(self.ctx)
            .await
            .map(|dispatch| dispatch.map(|dispatch| (dispatch.runtime_id, dispatch.boot_id)))
            .map_err(super::support::retained_store_error)
    }

    // formal: core — Supply the original retained Revive port. | recovery::ReviveSource::inspect_dispatched
    async fn inspect_dispatched(
        &self,
        successor: &Self::Target,
        dispatch: &Self::Dispatch,
    ) -> Result<Self::Receipt, Self::Error> {
        self.source
            .inspect_dispatched(
                self.worker.dependencies.adapter.as_ref(),
                successor,
                dispatch,
            )
            .await
    }

    // formal: core — Supply the original retained Revive port. | recovery::ReviveSource::prepare_resume
    fn prepare_resume(&self, request: Self::Target) -> Self::Launch {
        self.source.prepare_resume(request)
    }

    // formal: core — Supply the original retained Revive port. | SandboxWorker::retained_transition_permit
    async fn reserve_resume(&self) -> Result<Self::Permit, Self::Error> {
        self.worker
            .retained_transition_permit(
                self.store,
                self.ctx,
                self.sandbox,
                self.source.previous(),
                layer3_adapter::RuntimeTransitionAction::Resume,
                "revive.resume",
            )
            .await
    }

    // formal: core — Supply the original retained Revive port. | require_provider_placement
    fn check_placement(&self) -> Result<(), Self::Error> {
        require_provider_placement(self.ctx)
    }

    // formal: core — Supply the original retained Revive port. | recovery::ReviveSource::resume
    async fn resume(
        &self,
        successor: Self::Launch,
        permit: Self::Permit,
    ) -> Result<Self::Receipt, Self::Error> {
        self.source
            .resume(self.worker.dependencies.adapter.as_ref(), successor, permit)
            .await
    }

    // formal: core — Supply the original retained Revive port. | recovery::ReviveSource::verify_successor
    fn verify_successor(
        &self,
        dispatch: Option<&Self::Dispatch>,
        receipt: Self::Receipt,
    ) -> Result<Self::Receipt, Self::Error> {
        self.source.verify_successor(dispatch, receipt)
    }
}

impl SandboxWorker {
    /// Reconfirm the exact replacement boot immediately before sending the
    /// already durably admitted batch.
    // formal: core — Supply the original custody-guarded send to the Ops result adapter. | recovery::confirmed_revive_send
    pub(super) async fn send_confirmed_revive_batch(
        &self,
        ctx: &OperationContext,
        runtime: &RuntimeHandle,
        receiver: &layer3_adapter::wire::v4::RuntimeIdentity,
        batch: super::reopen_owned::RetainedReopenBatch,
        dispatch: &super::conversations::RetainedReopenDispatch,
    ) -> Result<super::conversations::DispatchedRetainedReopen, RetainedEffectError> {
        recovery::confirmed_revive_send(crate::sandbox::worker::with_confirmed_sandbox_receiver(
            ctx,
            runtime,
            receiver,
            batch.send(self.dependencies.adapter.as_ref(), runtime, dispatch),
        ))
        .await
    }

    // formal: core — Supply the original retained Store and provider to the Runner resume port. | recovery::resume_retained_sandbox
    pub(crate) async fn resume_retained_sandbox(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        recovery::resume_retained_sandbox(
            &self.config.deployment_id,
            ctx,
            sandbox,
            admitted_image,
            generation,
            funded_until,
            |source, successor| async move {
                resume_retained(
                    &ReviveEffects {
                        worker: self,
                        store,
                        ctx,
                        sandbox,
                        source,
                    },
                    successor,
                )
                .await
            },
        )
        .await
    }

    // formal: core — Supply the original retained permit read, stopped evidence and placement checks. | recovery::retained_transition_permit
    pub(super) async fn retained_transition_permit(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        adoption: &layer3_adapter::RuntimeAdoptionRequest,
        action: RuntimeTransitionAction,
        effect: &str,
    ) -> Result<layer3_adapter::RuntimeTransitionPermit, RetainedEffectError> {
        recovery::retained_transition_permit(
            self.dependencies.adapter.as_ref(),
            ctx,
            adoption,
            action,
            effect,
            || require_provider_placement(ctx),
            || scoped_transition_permit(ctx, action).map_err(retained_scope_error),
            || crate::sandbox::worker::stopped_sandbox_provider(ctx).map_err(retained_scope_error),
            |proposed| async move {
                store
                    .retained_transition_permit(ctx, sandbox, proposed.as_ref())
                    .await
            },
        )
        .await
    }

    // formal: core — Supply the original Store reads, private reservation and scoped bind. | recovery::qualify_retained_receiver
    pub(in crate::sandbox) async fn qualify_retained_receiver(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<OperationContext, SandboxStoreError> {
        let adapter = self.dependencies.adapter.as_ref();
        recovery::qualify_retained_receiver(
            adapter,
            ctx,
            store.retained_reopen_receipt(&ctx.sandbox_id),
            store.get_sandbox(&ctx.sandbox_id),
            |target| async move {
                store
                    .reserve_receiver_incarnation(
                        ctx,
                        ReceiverIncarnationTarget {
                            revision: target.revision,
                            runtime_id: &target.runtime_id,
                            generation: target.generation,
                            home_identity: &target.home_identity,
                        },
                    )
                    .await
            },
            |reservation, handle, observed| async move {
                crate::sandbox::receiver_incarnation::bind_verified_receiver(
                    store,
                    adapter,
                    ctx,
                    &reservation,
                    &handle,
                    &observed,
                )
                .await
            },
        )
        .await
    }
}

// formal: core — Preserve the original placement observation and classify its error. | retained_scope_error
pub(super) fn require_provider_placement(
    ctx: &OperationContext,
) -> Result<(), RetainedEffectError> {
    crate::sandbox::worker::require_sandbox_provider_placement(ctx)
        .map_err(super::support::retained_scope_error)
}

/// Rollback confirmation reports a withdrawn claim as an absent proof.
// formal: core — Map original placement readback through the proved scope disposition. | recovery::rollback_scope_result
pub(super) fn rollback_provider_placement(ctx: &OperationContext) -> layer3_adapter::Result<bool> {
    recovery::rollback_scope_result(
        crate::sandbox::worker::require_sandbox_provider_placement(ctx).map(|()| true),
    )
}

// formal: core — Reuse the original scope source and the exact signed permit before checking placement. | recovery::provider_replay_authorized
pub(super) fn provider_replay_authorized(
    ctx: &OperationContext,
    permit: &layer3_adapter::RuntimeTransitionPermit,
) -> layer3_adapter::Result<bool> {
    recovery::provider_replay_authorized(
        permit,
        scoped_transition_permit(ctx, permit.action),
        || rollback_provider_placement(ctx),
    )
}

// formal: core — Supply the stored permit observation from the matching provider effect. | retained_scope_read
fn scoped_transition_permit(
    ctx: &OperationContext,
    action: RuntimeTransitionAction,
) -> Result<
    Option<layer3_adapter::RuntimeTransitionPermit>,
    super::super::fenced_timeout::PhaseBError,
> {
    use crate::sandbox::worker::{pause_suspend_replay_permit, revive_resume_replay_permit};
    match retained_scope_read(
        matches!(action, RuntimeTransitionAction::Resume),
        || revive_resume_replay_permit(ctx),
        || pause_suspend_replay_permit(ctx),
    ) {
        RetainedScopeRead::Resume(read) => read(),
        RetainedScopeRead::Suspend(read) => read(),
    }
}
