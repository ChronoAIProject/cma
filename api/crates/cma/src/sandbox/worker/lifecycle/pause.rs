//! Fenced Pause on the original retained home.

use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStore;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer3_adapter::{AdapterError, Result};

use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, PhaseBError,
};
use crate::store::MongoSandboxStore;

use super::{
    home_recovery::RetainedTransitionPermitStore, support::RetainedEffectError, SandboxWorker,
};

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
        let lease = current
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        next.complete_lifecycle_runtime_suspension(
            &lease.owner_member,
            lease.op_fence,
            at.to_owned(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(next)
    }
}

impl SandboxWorker {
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
            .ok_or(PhaseBError::CustodyLost)?;
        let receipt = self
            .suspend_admitted_sandbox(store, &sandbox, ctx)
            .await
            .map_err(RetainedEffectError::phase_b)?;
        self.funding
            .settle(&sandbox, std::time::SystemTime::now())
            .await
            .map_err(|_| wait())?;
        Ok(receipt)
    }

    pub(super) async fn suspend_admitted_sandbox(
        &self,
        store: &impl RetainedTransitionPermitStore,
        sandbox: &Sandbox,
        ctx: &OperationContext,
    ) -> std::result::Result<RetainedPauseReceipt, RetainedEffectError> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::Executing
            || sandbox.status != SandboxStatus::Pausing
        {
            return Err(RetainedEffectError::CustodyLost);
        }
        let runtime = sandbox
            .runtime
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("Op 6 runtime binding is absent".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 6 retained home is absent".into()))?;
        home.validate_for(sandbox)
            .map_err(|error| AdapterError::Rejected(error.to_string()))?;
        if runtime.provision_generation != Some(ctx.runtime_generation) {
            return Err(RetainedEffectError::CustodyLost);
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
        let agents = self
            .lifecycle_agents(sandbox)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?;
        for agent in agents
            .iter()
            .filter(|agent| agent.status == layer2_core::sandbox::AgentStatus::Paused)
        {
            self.dependencies.registry.fence(
                &agent.id,
                agent.conversation.runtime_generation,
                agent.work.next_fence,
            );
        }
        store.require_placement(ctx)?;
        self.dependencies
            .adapter
            .suspend_runtime_with_permit(&adoption, &permit)
            .await?;
        self.dependencies
            .adapter
            .verify_suspended_runtime(&adoption)
            .await?;
        tracing::info!(
            sandbox_id = %sandbox.id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation = adoption.generation,
            home_identity = %home.home_identity,
            deadline_at_ms = ctx.lease.deadline_at_ms,
            "Pause confirmed provider compute absence"
        );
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
        let outcome = store
            .publish_retained_pause(ctx, &proof_sha256, |current| {
                receipt.prepare_publication(current, at)
            })
            .await?;
        if matches!(outcome, Confirmed::Applied(()) | Confirmed::Replayed(())) {
            tracing::info!(
                sandbox_id = %ctx.sandbox_id,
                operation_id = %ctx.lease.op_id,
                fence = ctx.lease.op_fence,
                receipt_sha256 = %proof_sha256,
                "Pause publication confirmed"
            );
        }
        Ok(outcome)
    }

    /// Op 6 can restore Active only after the DB closes dispatch and the
    /// provider confirms the original boot can still serve.
    pub(in crate::sandbox) async fn fence_retained_pause_for_cancellation(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> Result<Option<crate::sandbox::worker::fenced_timeout::QuiescenceProof>> {
        use crate::sandbox::worker::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        };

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
                if !super::home_recovery::provider_replay_authorized(ctx, &permit)? {
                    return Ok(None);
                }
                adapter.fence_runtime_transition(&request, &permit).await?;
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        let (handle, status) = crate::sandbox::runtime_attachment::inspect_bound_runtime(
            adapter,
            sandbox,
            &self.config.deployment_id,
        )
        .await?;
        let Some(status) = status.filter(|status| {
            status.installation_ready && status.credential_ready && !status.restore_pending
        }) else {
            return Ok(None);
        };
        Ok(QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::RetainedRuntime {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().to_string(),
                    runtime_generation: status.generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                runtime_id: handle.0,
                boot_id: status.boot_id,
                home_identity: status.home_identity,
                suspend_dispatch_closed: true,
                original_runtime_ready: true,
            },
        ))
    }

    pub(in crate::sandbox) async fn publish_cancelled_retained_pause(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
    ) -> std::result::Result<Confirmed<()>, layer2_core::sandbox::store::SandboxStoreError> {
        store
            .publish_retained_pause_cancellation(ctx, proof, cause, at, |current| {
                cancelled_pause_snapshot(current, ctx, at)
            })
            .await
    }
}

pub(in crate::sandbox) fn cancelled_pause_snapshot(
    current: &Sandbox,
    ctx: &OperationContext,
    at: &str,
) -> std::result::Result<Sandbox, layer2_core::sandbox::store::SandboxStoreError> {
    use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
    use layer2_core::sandbox::store::SandboxStoreError;

    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = &ctx.quiescence_target
    else {
        return Err(SandboxStoreError::Conflict);
    };
    let original = current
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    if current.id != ctx.sandbox_id
        || current.status != SandboxStatus::Pausing
        || original.runtime_id != *runtime_id
        || original.boot_id.as_ref() != Some(boot_id)
        || original.provision_generation != Some(ctx.runtime_generation)
        || current
            .retained_home_recovery()
            .is_none_or(|home| home.home_identity != *home_identity)
        || layer2_core::seconds_from_rfc3339(at).is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut next = current.clone();
    next.lifecycle.home_recovery = None;
    next.lifecycle.paused_notice = None;
    next.transition(SandboxStatus::Active, at.to_owned(), None)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(next)
}

#[cfg(test)]
pub(in crate::sandbox) use fixture::NumberedPauseFixture;

#[cfg(test)]
mod fixture {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{Outcome, QuiescenceTarget};
    use crate::sandbox::worker_tests::harness::NumberedFixtureOperation;
    use layer2_core::sandbox::store::{InMemorySandboxStore, SandboxStoreError};
    use layer2_core::sandbox::AgentStatus;
    use std::time::{Duration, SystemTime};

    use super::super::home_recovery::fixture::{defer, FixtureClock, FixturePermitStore};

    pub(in crate::sandbox) struct NumberedPauseFixture;

    #[async_trait::async_trait]
    impl NumberedFixtureOperation for NumberedPauseFixture {
        fn target(
            &self,
            parent: &Sandbox,
        ) -> std::result::Result<(u64, QuiescenceTarget), SandboxStoreError> {
            let runtime = parent.runtime.as_ref().ok_or(SandboxStoreError::Conflict)?;
            let home = parent
                .retained_home_recovery()
                .ok_or(SandboxStoreError::Conflict)?;
            let generation = runtime
                .provision_generation
                .ok_or(SandboxStoreError::Conflict)?;
            Ok((
                generation,
                QuiescenceTarget::RetainedRuntime {
                    runtime_id: runtime.runtime_id.clone(),
                    boot_id: runtime.boot_id.clone().ok_or(SandboxStoreError::Conflict)?,
                    home_identity: home.home_identity.clone(),
                },
            ))
        }

        async fn execute(
            &self,
            worker: &SandboxWorker,
            store: &InMemorySandboxStore,
            claim: &OperationContext,
            now: SystemTime,
        ) -> std::result::Result<Outcome, SandboxStoreError> {
            let clock = FixtureClock::new(now)?;
            let now_ms = clock.now_ms();
            if claim.lease.phase == OpExecPhase::FencingRollback {
                return Ok(Outcome::AwaitingQuiescence);
            }
            if now_ms >= claim.lease.deadline_at_ms {
                return defer(store, claim, now_ms, PhaseBError::Fatal);
            }
            let Some(parent) =
                store.read_numbered_sandbox_execution(&claim.sandbox_id, &claim.lease, now_ms)
            else {
                return Ok(Outcome::StaleFence);
            };
            if worker.lifecycle_agents(&parent).await?.iter().any(|agent| {
                agent.status.is_live()
                    && !matches!(agent.status, AgentStatus::Starting | AgentStatus::Paused)
            }) {
                return Err(SandboxStoreError::Conflict);
            }
            let permits = FixturePermitStore {
                store,
                clock: &clock,
            };
            let receipt = match worker
                .suspend_admitted_sandbox(&permits, &parent, claim)
                .await
            {
                Ok(receipt) => receipt,
                Err(error) => return defer(store, claim, clock.now_ms(), error.phase_b()),
            };
            if worker.funding.settle(&parent, clock.now()).await.is_err() {
                return defer(
                    store,
                    claim,
                    clock.now_ms(),
                    PhaseBError::RetryAfter(Duration::from_secs(1)),
                );
            }
            let next =
                receipt.prepare_publication(&parent, &layer2_core::rfc3339_at(clock.now()))?;
            match store.publish_numbered_sandbox_success(&parent, next, Vec::new(), clock.now_ms())
            {
                Ok(()) => Ok(Outcome::Published),
                Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                    Ok(Outcome::StaleFence)
                }
                Err(error) => Err(error),
            }
        }
    }
}
