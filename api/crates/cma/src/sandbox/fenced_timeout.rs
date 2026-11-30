//! Timeout fencing shared by Sandbox, Workspace, and Agent operations.

use std::future::Future;
use std::time::Duration;

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle_v2::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperationResource {
    Sandbox,
    Workspace(String),
    Agent(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OperationContext {
    pub sandbox_id: SandboxId,
    pub resource: OperationResource,
    pub lease: ActiveOpLease,
    pub owner_epoch: u64,
    pub runtime_generation: u64,
    pub quiescence_target: QuiescenceTarget,
}

impl OperationContext {
    pub(crate) fn resource_id(&self) -> &str {
        match &self.resource {
            OperationResource::Sandbox => self.sandbox_id.as_str(),
            OperationResource::Workspace(id) | OperationResource::Agent(id) => id,
        }
    }

    pub(crate) fn keys(&self) -> DeterministicKeyTree {
        DeterministicKeyTree::new(self.resource_id(), &self.lease.op_id, self.lease.op_fence)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProviderObjectVersion {
    pub uid: String,
    pub resource_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuiescenceTarget {
    Allocation {
        allocation_id: String,
        claim: Option<ProviderObjectVersion>,
        controller: Option<ProviderObjectVersion>,
    },
    AgentSlot {
        runtime_id: String,
        slot: String,
        authority_fence: u64,
    },
}

/// Facts observed after the external fence took effect on the recorded target.
#[derive(Debug)]
pub(crate) enum QuiescenceEvidence {
    Allocation {
        target: QuiescenceTarget,
        late_requests_fenced: bool,
        inventory_complete: bool,
        surviving_pods: usize,
    },
    AgentSlot {
        runtime_id: String,
        slot: String,
        authority_fence: u64,
        surviving_processes: usize,
    },
}

#[derive(Debug)]
pub(crate) struct QuiescenceProof(OperationContext);

impl QuiescenceProof {
    pub(crate) fn confirm(ctx: &OperationContext, evidence: QuiescenceEvidence) -> Option<Self> {
        let verified = match (&ctx.quiescence_target, evidence) {
            (
                expected @ QuiescenceTarget::Allocation {
                    allocation_id,
                    claim,
                    controller,
                },
                QuiescenceEvidence::Allocation {
                    target,
                    late_requests_fenced: true,
                    inventory_complete: true,
                    surviving_pods: 0,
                },
            ) => {
                !allocation_id.is_empty()
                    && claim
                        .iter()
                        .chain(controller)
                        .all(|id| !id.uid.is_empty() && !id.resource_version.is_empty())
                    && expected == &target
            }
            (
                QuiescenceTarget::AgentSlot {
                    runtime_id: expected_runtime,
                    slot: expected_slot,
                    authority_fence: old_fence,
                },
                QuiescenceEvidence::AgentSlot {
                    runtime_id,
                    slot,
                    authority_fence,
                    surviving_processes: 0,
                },
            ) => {
                !runtime_id.is_empty()
                    && !slot.is_empty()
                    && expected_runtime == &runtime_id
                    && expected_slot == &slot
                    && authority_fence > *old_fence
            }
            _ => false,
        };
        verified.then(|| Self(ctx.clone()))
    }

    pub(crate) fn matches(&self, ctx: &OperationContext) -> bool {
        let observed = &self.0;
        observed.sandbox_id == ctx.sandbox_id
            && observed.resource == ctx.resource
            && observed.lease.op_id == ctx.lease.op_id
            && observed.lease.op_kind == ctx.lease.op_kind
            && observed.lease.op_fence == ctx.lease.op_fence
            && observed.lease.owner_member == ctx.lease.owner_member
            && observed.lease.deadline_at_ms == ctx.lease.deadline_at_ms
            && observed.owner_epoch == ctx.owner_epoch
            && observed.runtime_generation == ctx.runtime_generation
            && observed.quiescence_target == ctx.quiescence_target
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RollbackCause {
    Deadline,
    EffectRefused,
}

#[derive(Debug)]
pub(crate) enum PhaseBError {
    RetryAfter(Duration),
    Fatal,
}

/// A transaction result after commit or authoritative readback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Confirmed<T> {
    Applied(T),
    Replayed(T),
    StaleFence,
    Superseded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Published,
    RolledBack,
    RetryScheduled,
    AwaitingQuiescence,
    StaleFence,
    Superseded,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ExecError {
    #[error(transparent)]
    Store(#[from] SandboxStoreError),
    #[error("rollback evidence does not match the admitted operation")]
    MismatchedProof,
}

#[async_trait::async_trait]
pub(crate) trait TimeoutPersistence: Send + Sync {
    /// Install R1 and keep its original cause. None requests a confirmed R1
    /// read for recovery after restart.
    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError>;

    async fn schedule_retry(
        &self,
        ctx: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

pub(crate) struct FencedTimeoutGuard<'a> {
    persistence: &'a dyn TimeoutPersistence,
    now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
}

impl<'a> FencedTimeoutGuard<'a> {
    pub(crate) fn new(
        persistence: &'a dyn TimeoutPersistence,
        now_ms: &'a (dyn Fn() -> i64 + Send + Sync),
    ) -> Self {
        Self {
            persistence,
            now_ms,
        }
    }

    /// C checks Executing in its guarded transaction. R checks FencingRollback
    /// and the proof under current custody in its guarded transaction.
    pub(crate) async fn run<T>(
        &self,
        ctx: &OperationContext,
        phase_b: impl Future<Output = Result<T, PhaseBError>>,
        fence_and_confirm: impl AsyncFnOnce(
            &OperationContext,
        ) -> Result<Option<QuiescenceProof>, ExecError>,
        commit_c: impl AsyncFnOnce(T) -> Result<Confirmed<()>, SandboxStoreError>,
        commit_r: impl AsyncFnOnce(
            QuiescenceProof,
            RollbackCause,
        ) -> Result<Confirmed<()>, SandboxStoreError>,
    ) -> Result<Outcome, ExecError> {
        let deadline = ctx.lease.deadline_at_ms;
        let cause = if ctx.lease.phase == OpExecPhase::FencingRollback {
            None
        } else {
            let remaining_ms = deadline.saturating_sub((self.now_ms)());
            if remaining_ms <= 0 {
                Some(RollbackCause::Deadline)
            } else {
                match tokio::time::timeout(Duration::from_millis(remaining_ms as u64), phase_b)
                    .await
                {
                    Ok(Ok(output)) if (self.now_ms)() < deadline => {
                        return Ok(outcome(commit_c(output).await?, Outcome::Published));
                    }
                    Ok(Err(PhaseBError::RetryAfter(delay))) if (self.now_ms)() < deadline => {
                        let delay_ms = i64::try_from(delay.as_millis()).unwrap_or(i64::MAX);
                        let ready_at = (self.now_ms)().saturating_add(delay_ms).min(deadline);
                        let result = self.persistence.schedule_retry(ctx, ready_at).await?;
                        return Ok(outcome(result, Outcome::RetryScheduled));
                    }
                    Ok(Err(PhaseBError::Fatal)) if (self.now_ms)() < deadline => {
                        Some(RollbackCause::EffectRefused)
                    }
                    _ => Some(RollbackCause::Deadline),
                }
            }
        };
        let cause = match self.persistence.mark_fencing_rollback(ctx, cause).await? {
            Confirmed::Applied(cause) | Confirmed::Replayed(cause) => cause,
            Confirmed::StaleFence => return Ok(Outcome::StaleFence),
            Confirmed::Superseded => return Ok(Outcome::Superseded),
        };
        let Some(proof) = fence_and_confirm(ctx).await? else {
            return Ok(Outcome::AwaitingQuiescence);
        };
        if !proof.matches(ctx) {
            return Err(ExecError::MismatchedProof);
        }
        Ok(outcome(commit_r(proof, cause).await?, Outcome::RolledBack))
    }
}

fn outcome(result: Confirmed<()>, applied: Outcome) -> Outcome {
    match result {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => applied,
        Confirmed::StaleFence => Outcome::StaleFence,
        Confirmed::Superseded => Outcome::Superseded,
    }
}
