//! Native retained-home effects for Pause and same-image Revive.

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{
    AdapterError, Result, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStatus, RuntimeTransitionAction, RuntimeTransitionPermit,
};

use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, PhaseBError,
};
use crate::store::MongoSandboxStore;

use super::SandboxWorker;

pub(in crate::sandbox) struct RetainedPauseReceipt {
    runtime: layer2_core::sandbox::RuntimeBinding,
    home_identity: String,
}

impl RetainedPauseReceipt {
    /// Prepare the paused aggregate from newly checked durable state and the
    /// exact provider suspension receipt. The caller publishes it under Op 6.
    pub(super) fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
        use layer2_core::sandbox::store::SandboxStoreError;

        if current.status != SandboxStatus::Pausing
            || current.runtime.as_ref() != Some(&self.runtime)
            || current
                .retained_home_recovery()
                .is_none_or(|home| home.home_identity != self.home_identity)
            || layer2_core::seconds_from_rfc3339(at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = current.clone();
        next.lifecycle.suspended_runtime = next.runtime.take().map(Box::new);
        next.lifecycle.operation = None;
        next.transition(SandboxStatus::Paused, at.to_owned(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(next)
    }
}

pub(in crate::sandbox) struct RetainedReviveBatch {
    payload_sha256: String,
    dispatched: super::conversations::DispatchedRetainedReopen,
}

impl RetainedReviveBatch {
    pub(in crate::sandbox) async fn publish(
        self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        now_ms: i64,
        at: &str,
    ) -> std::result::Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::SandboxStoreError;
        use sha2::{Digest, Sha256};

        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let result = format!("{:x}", Sha256::digest(encoded));
        store
            .publish_retained_revive(ctx, &self.payload_sha256, &result, |current| {
                let authority = super::reopen_owned::ReopenAuthority {
                    lease: &current.lease,
                    originating_fence: ctx.lease.originating_fence(),
                    owner_epoch: ctx.owner_epoch,
                    runtime: current.receiver,
                    attempt: super::reopen_owned::ReopenAttempt::Revive,
                    now_ms,
                };
                let verified = self
                    .dispatched
                    .verify_publication(&authority, &current.runtime, &current.agents)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                let reopen = VerifiedReviveBatch {
                    sandbox: current.sandbox,
                    agents: current.agents,
                    runtime: authority.runtime,
                    handle: current.runtime,
                    verified,
                };
                let mutation = reopen.prepare_publication(at)?;
                Ok((mutation, reopen.verified.acknowledged_tombstones().to_vec()))
            })
            .await
    }
}

pub(super) struct VerifiedReviveBatch {
    pub(super) sandbox: Sandbox,
    pub(super) agents: Vec<layer2_core::sandbox::Agent>,
    pub(super) runtime: layer3_adapter::wire::v4::RuntimeIdentity,
    pub(super) handle: RuntimeHandle,
    pub(super) verified: super::publish_active::VerifiedRetainedReopen,
}

impl SandboxWorker {
    /// The adapter waits for exact controller suspension and complete compute
    /// absence before it reports success.
    pub(super) async fn suspend_retained_sandbox(&self, sandbox: &Sandbox) -> Result<()> {
        let binding = sandbox.runtime.as_ref().ok_or_else(|| {
            AdapterError::Rejected("Pause has no recorded runtime binding".into())
        })?;
        let request = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        self.dependencies.adapter.suspend_runtime(&request).await
    }

    pub(in crate::sandbox) async fn execute_retained_pause(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> std::result::Result<RetainedPauseReceipt, PhaseBError> {
        use std::time::Duration;

        let wait = || PhaseBError::RetryAfter(Duration::from_secs(1));
        let sandbox = store
            .get_sandbox(&ctx.sandbox_id)
            .await
            .map_err(|_| wait())?
            .ok_or(PhaseBError::Fatal)?;
        self.suspend_admitted_sandbox(store, &sandbox, ctx)
            .await
            .map_err(|error| match error {
                AdapterError::Unavailable(_) | AdapterError::InputAuthorityUnavailable(_) => wait(),
                _ => PhaseBError::Fatal,
            })
    }

    async fn suspend_admitted_sandbox(
        &self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        ctx: &OperationContext,
    ) -> Result<RetainedPauseReceipt> {
        let runtime = sandbox
            .runtime
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("Op 6 runtime binding is absent".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 6 retained home is absent".into()))?;
        home.validate_for(sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::Executing
            || sandbox.status != SandboxStatus::Pausing
            || runtime.provision_generation != Some(ctx.runtime_generation)
        {
            return Err(AdapterError::Rejected("Op 6 admission changed".into()));
        }
        let adoption = retained_runtime_request(sandbox, runtime, &self.config.deployment_id)?;
        let permit = self
            .retained_transition_permit(
                store,
                ctx,
                sandbox,
                &adoption,
                layer3_adapter::RuntimeTransitionAction::Suspend,
                "pause.suspend",
            )
            .await?;
        self.dependencies
            .adapter
            .suspend_runtime_with_permit(&adoption, &permit)
            .await?;
        self.dependencies
            .adapter
            .verify_suspended_runtime(&adoption)
            .await?;
        Ok(RetainedPauseReceipt {
            runtime: runtime.clone(),
            home_identity: home.home_identity.clone(),
        })
    }

    pub(in crate::sandbox) async fn publish_admitted_pause(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        receipt: RetainedPauseReceipt,
        at: &str,
    ) -> std::result::Result<
        crate::sandbox::worker::fenced_timeout::Confirmed<()>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::SandboxStoreError;
        use sha2::{Digest, Sha256};

        let evidence = serde_json::to_vec(&(&receipt.runtime, &receipt.home_identity))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let proof_sha256 = format!("{:x}", Sha256::digest(evidence));
        store
            .publish_retained_pause(ctx, &proof_sha256, |current| {
                receipt.prepare_publication(current, at)
            })
            .await
    }

    /// Op 6 can restore Active only after the DB closes dispatch and the
    /// provider confirms the original boot can still serve.
    pub(in crate::sandbox) async fn fence_retained_pause_for_cancellation(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> Result<Option<RuntimeStatus>> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || sandbox.status != SandboxStatus::Pausing
        {
            return Ok(None);
        }
        let binding = sandbox
            .runtime
            .as_ref()
            .filter(|runtime| runtime.provision_generation == Some(ctx.runtime_generation))
            .ok_or_else(|| AdapterError::Rejected("Op 6 original runtime changed".into()))?;
        let request = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let adapter = self.dependencies.adapter.as_ref();
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                adapter.fence_runtime_transition(&request, &permit).await?;
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        let (_, status) = crate::sandbox::runtime_attachment::inspect_bound_runtime(
            adapter,
            sandbox,
            &self.config.deployment_id,
        )
        .await?;
        Ok(status.filter(|status| status.installation_ready && !status.restore_pending))
    }

    /// The dispatcher supplies the image and generation from the fenced
    /// admission document. Return the observed boot for the reopen batch.
    #[allow(dead_code, reason = "B1 wires the scoped Op 7 effects at cutover")]
    pub(crate) async fn resume_retained_sandbox(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        admitted_image: &str,
        generation: u64,
        funded_until: Option<u64>,
    ) -> Result<(RuntimeHandle, RuntimeStatus)> {
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .filter(|binding| binding.runtime_version == admitted_image)
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained image changed".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
        home.validate_for(sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if sandbox.status != SandboxStatus::Reviving
            || ctx.sandbox_id != sandbox.id
            || ctx.runtime_generation != generation
            || sandbox.runtime.is_some()
            || admitted_image.is_empty()
            || generation != sandbox.lifecycle.runtime_generation_high_water
            || generation <= home.source_generation
        {
            return Err(AdapterError::Rejected("Op 7 admission changed".into()));
        }

        let previous = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        if previous.spec.runtime_image.as_deref() != Some(admitted_image) {
            return Err(AdapterError::Rejected("Op 7 adoption image changed".into()));
        }
        let mut successor = RuntimeProvisionRequest::new(
            generation,
            retained_revive_successor(sandbox, &previous, generation).spec,
        );
        successor.funded_until = funded_until;
        let adapter = &self.dependencies.adapter;
        let permit = self
            .retained_transition_permit(
                store,
                ctx,
                sandbox,
                &previous,
                layer3_adapter::RuntimeTransitionAction::Resume,
                "revive.resume",
            )
            .await?;
        let handle = adapter
            .resume_runtime_with_permit(&previous, &successor, &permit)
            .await?;
        if handle != previous.handle {
            return Err(AdapterError::Rejected(
                "Op 7 changed the retained runtime handle".into(),
            ));
        }
        let status = adapter.runtime_status(&handle).await?;
        status.validate_for(&layer3_adapter::RuntimeStatusRequest {
            sandbox_id: sandbox.id.to_string(),
            generation,
            home_identity: home.home_identity.clone(),
        })?;
        if !status.installation_ready
            || status.restore_pending
            || binding.boot_id.as_ref() == Some(&status.boot_id)
        {
            return Err(AdapterError::Rejected(
                "Op 7 successor boot did not confirm the retained home".into(),
            ));
        }
        Ok((handle, status))
    }

    async fn retained_transition_permit(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        adoption: &layer3_adapter::RuntimeAdoptionRequest,
        action: layer3_adapter::RuntimeTransitionAction,
        effect: &str,
    ) -> Result<layer3_adapter::RuntimeTransitionPermit> {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                return Ok(permit);
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => {
                return Err(AdapterError::Rejected(
                    "retained transition lost its fence".into(),
                ));
            }
        }
        let key = ctx.keys().supervisor_operation_key(effect);
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(adoption, key.as_str(), action)
            .await?;
        match store
            .retained_transition_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => Ok(permit),
            _ => Err(AdapterError::Rejected(
                "retained transition permit was superseded".into(),
            )),
        }
    }

    /// Fence the original resume and confirm that the exact retained
    /// predecessor or attempted successor has no surviving compute.
    pub(in crate::sandbox) async fn fence_retained_revive_for_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> Result<Option<RuntimeAdoptionRequest>> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || sandbox.status != SandboxStatus::Reviving
            || ctx.runtime_generation != sandbox.lifecycle.runtime_generation_high_water
        {
            return Ok(None);
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained runtime is absent".into()))?;
        let source = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let adapter = self.dependencies.adapter.as_ref();
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                adapter.fence_runtime_transition(&source, &permit).await?;
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {
                adapter.verify_suspended_runtime(&source).await?;
                return Ok(Some(source));
            }
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        if adapter.verify_suspended_runtime(&source).await.is_ok() {
            return Ok(Some(source));
        }

        let attempted = retained_revive_successor(sandbox, &source, ctx.runtime_generation);
        if adapter.verify_suspended_runtime(&attempted).await.is_err() {
            let Some(permit) = self
                .retained_revive_rollback_permit(store, ctx, sandbox, &attempted)
                .await?
            else {
                return Ok(None);
            };
            adapter
                .suspend_runtime_with_permit(&attempted, &permit)
                .await?;
            adapter.verify_suspended_runtime(&attempted).await?;
        }
        Ok(Some(attempted))
    }

    async fn retained_revive_rollback_permit(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        attempted: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeTransitionPermit>> {
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .retained_revive_rollback_permit(ctx, sandbox, None)
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                return Ok(Some(permit));
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        let key = ctx
            .keys()
            .supervisor_operation_key("revive.rollback_suspend");
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(attempted, key.as_str(), RuntimeTransitionAction::Suspend)
            .await?;
        match store
            .retained_revive_rollback_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(permit) | Confirmed::Replayed(permit) => Ok(permit),
            Confirmed::StaleFence | Confirmed::Superseded => Ok(None),
        }
    }

    /// Batch effects begin only after the exact boot and payload are durable.
    /// Drop the Mongo session before making the receiver call.
    pub(in crate::sandbox) async fn dispatch_retained_reopen(
        &self,
        store: &crate::store::MongoSandboxStore,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        observed: &RuntimeStatus,
        batch: super::reopen_owned::RetainedReopenBatch,
    ) -> Result<RetainedReviveBatch> {
        use crate::sandbox::worker::fenced_timeout::Confirmed;

        let dispatch = batch.dispatch_identity(runtime)?;
        match store
            .confirm_revive_batch_dispatch(
                ctx,
                sandbox,
                runtime,
                observed,
                &dispatch.payload_sha256,
            )
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {
                let dispatched = batch
                    .send(self.dependencies.adapter.as_ref(), runtime, &dispatch)
                    .await?;
                Ok(RetainedReviveBatch {
                    payload_sha256: dispatch.payload_sha256,
                    dispatched,
                })
            }
            Confirmed::StaleFence | Confirmed::Superseded => Err(AdapterError::Rejected(
                "Op 7 batch lost its admitted authority".into(),
            )),
        }
    }
}

fn retained_revive_successor(
    sandbox: &Sandbox,
    source: &RuntimeAdoptionRequest,
    generation: u64,
) -> RuntimeAdoptionRequest {
    let mut successor = source.clone();
    successor.generation = generation;
    successor.spec.reaches = sandbox
        .credential
        .effective_reaches()
        .iter()
        .map(ToString::to_string)
        .collect();
    successor
}

impl VerifiedReviveBatch {
    pub(super) fn prepare_publication(
        &self,
        at: &str,
    ) -> std::result::Result<
        layer2_core::sandbox::store::SandboxLifecycleMutation,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use layer2_core::sandbox::store::{
            SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
            SandboxStoreError,
        };
        use layer2_core::sandbox::{RuntimeBinding, SandboxEventKind};

        let current = &self.sandbox;
        let source = current
            .lifecycle
            .suspended_runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        if layer2_core::seconds_from_rfc3339(at).is_none()
            || current.status != SandboxStatus::Reviving
            || source.runtime_id != self.handle.0
            || current.lifecycle.runtime_generation_high_water != self.runtime.generation
            || current.credential.pending.is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let agents = retained_reopen_agent_mutations(
            &self.verified,
            &self.agents,
            self.runtime.generation,
            at,
        )?;
        let mut next = current.clone();
        next.runtime = Some(RuntimeBinding {
            boot_id: Some(self.runtime.boot_id.clone()),
            runtime_id: self.handle.0.clone(),
            runtime_version: source.runtime_version.clone(),
            provision_generation: Some(self.runtime.generation),
            bound_at: at.to_owned(),
        });
        next.lifecycle.suspended_runtime = None;
        next.lifecycle.home_recovery = None;
        next.lifecycle.operation = None;
        next.lifecycle.paused_notice = None;
        next.lifecycle.interruption = None;
        next.credential.delivered = true;
        next.transition(SandboxStatus::Active, at.to_owned(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut events = vec![
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Active,
            },
            SandboxEventKind::Revived,
        ];
        events.extend(
            agents
                .iter()
                .map(|change| SandboxEventKind::AgentStatusChanged {
                    agent_id: change.agent.id.clone(),
                    from: layer2_core::sandbox::AgentStatus::Paused,
                    to: change.agent.status,
                }),
        );
        Ok(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(current),
            sandbox: next,
            agents,
            agent_scope: SandboxLifecycleAgentScope::AllLive,
            appended_at: at.to_owned(),
            events,
        })
    }
}

/// Prepare every slot outcome before the parent, Agent logs, command
/// settlement, and exact tombstone acknowledgement commit together.
pub(super) fn retained_reopen_agent_mutations(
    verified: &super::publish_active::VerifiedRetainedReopen,
    current_agents: &[layer2_core::sandbox::Agent],
    generation: u64,
    at: &str,
) -> std::result::Result<
    Vec<layer2_core::sandbox::store::SandboxLifecycleAgentMutation>,
    layer2_core::sandbox::store::SandboxStoreError,
> {
    use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, TypedFailure};
    use layer3_adapter::wire::v4::AgentReopenOutcome;

    verified
        .outcomes()
        .iter()
        .map(|(position, outcome)| {
            let current = current_agents
                .iter()
                .find(|agent| agent.id == position.id)
                .filter(|agent| position.matches(agent))
                .ok_or(SandboxStoreError::Conflict)?;
            if current.status != AgentStatus::Paused
                || current.conversation.active_turn.is_some()
                || current.conversation.turn_timeout.is_some()
                || current
                    .conversation
                    .runtime_generation
                    .is_none_or(|previous| previous >= generation)
            {
                return Err(SandboxStoreError::Conflict);
            }

            let mut next = current.clone();
            match outcome {
                AgentReopenOutcome::Reopened(_) => {
                    next.conversation.runtime_generation = Some(generation);
                    next.transition(AgentStatus::Ready, at.to_owned(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                }
                AgentReopenOutcome::AgentFault(fault) => {
                    // The failed slot keeps its original conversation and
                    // does not claim the replacement generation.
                    next.status = AgentStatus::Failed;
                    next.failure = Some(TypedFailure {
                        class: fault.code.clone(),
                        detail: fault.detail.clone(),
                    });
                    next.revision = next
                        .revision
                        .checked_add(1)
                        .ok_or(SandboxStoreError::Conflict)?;
                    next.updated_at = at.to_owned();
                }
            }
            next.conversation.last_seq = next
                .conversation
                .last_seq
                .checked_add(1)
                .ok_or(SandboxStoreError::SequenceConflict)?;
            next.validate_conversation()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let log = AgentLogKind::StatusChanged {
                from: current.status,
                to: next.status,
            };
            Ok(SandboxLifecycleAgentMutation {
                expected_revision: current.revision,
                agent: next,
                logs: vec![log],
            })
        })
        .collect()
}
