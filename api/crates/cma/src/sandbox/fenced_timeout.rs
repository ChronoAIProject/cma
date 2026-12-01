//! Timeout fencing shared by Sandbox, Workspace, and Agent operations.

use std::future::Future;
use std::time::Duration;

use layer2_core::operation_keys::{DerivedOpKey, DeterministicKeyTree};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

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
    pub attempt: u32,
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
        self.lease.effect_keys(self.resource_id())
    }

    pub(crate) fn quiescence_key(&self) -> DerivedOpKey {
        let action = match self.quiescence_target {
            QuiescenceTarget::Allocation { .. } => "rollback.fence_allocation",
            QuiescenceTarget::AgentSlot { .. } => "rollback.fence_agent_slot",
        };
        self.keys().supervisor_operation_key(action)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProviderObjectVersion {
    pub uid: String,
    pub resource_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum QuiescenceTarget {
    Allocation {
        allocation_id: String,
        claim: Option<ProviderObjectVersion>,
        controller: Option<ProviderObjectVersion>,
    },
    AgentSlot {
        runtime_id: String,
        boot_id: String,
        slot: String,
        authority_fence: u64,
    },
}

/// Identity confirmed by the effect receipt and bound to its observation.
#[derive(Debug, Serialize)]
pub(crate) struct QuiescenceAuthority {
    /// Action ID echoed by the authenticated receipt.
    pub action_key: String,
    pub runtime_generation: u64,
    pub owner_member: String,
    pub owner_epoch: u64,
}

/// Facts observed after the external fence took effect on the recorded target.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum QuiescenceEvidence {
    Allocation {
        authority: QuiescenceAuthority,
        target: QuiescenceTarget,
        late_requests_fenced: bool,
        inventory_complete: bool,
        surviving_pods: usize,
    },
    AgentSlot {
        authority: QuiescenceAuthority,
        runtime_id: String,
        boot_id: String,
        slot: String,
        authority_fence: u64,
        surviving_processes: usize,
    },
}

#[derive(Debug)]
pub(crate) struct QuiescenceProof(QuiescenceEvidence);

pub(crate) trait RollbackConfirmation {
    fn proof(&self) -> &QuiescenceProof;
}

impl RollbackConfirmation for QuiescenceProof {
    fn proof(&self) -> &QuiescenceProof {
        self
    }
}

impl<T> RollbackConfirmation for (QuiescenceProof, T) {
    fn proof(&self) -> &QuiescenceProof {
        &self.0
    }
}

impl QuiescenceProof {
    pub(crate) fn confirm(ctx: &OperationContext, evidence: QuiescenceEvidence) -> Option<Self> {
        let proof = Self(evidence);
        proof.matches(ctx).then_some(proof)
    }

    pub(crate) fn observation(&self) -> &QuiescenceEvidence {
        &self.0
    }

    pub(crate) fn matches(&self, ctx: &OperationContext) -> bool {
        if ctx.lease.phase != OpExecPhase::FencingRollback {
            return false;
        }
        let observed_authority = match self.observation() {
            QuiescenceEvidence::Allocation { authority, .. }
            | QuiescenceEvidence::AgentSlot { authority, .. } => authority,
        };
        if observed_authority.action_key != ctx.quiescence_key().as_str()
            || observed_authority.runtime_generation != ctx.runtime_generation
            || observed_authority.owner_member != ctx.lease.owner_member
            || observed_authority.owner_epoch != ctx.owner_epoch
        {
            return false;
        }
        match (&ctx.quiescence_target, self.observation()) {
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
                    ..
                },
            ) => {
                !allocation_id.is_empty()
                    && claim
                        .iter()
                        .chain(controller)
                        .all(|id| !id.uid.is_empty() && !id.resource_version.is_empty())
                    && expected == target
            }
            (
                QuiescenceTarget::AgentSlot {
                    runtime_id: expected_runtime,
                    boot_id: expected_boot,
                    slot: expected_slot,
                    authority_fence: old_fence,
                },
                QuiescenceEvidence::AgentSlot {
                    runtime_id,
                    boot_id,
                    slot,
                    authority_fence,
                    surviving_processes: 0,
                    ..
                },
            ) => {
                !runtime_id.is_empty()
                    && !boot_id.is_empty()
                    && !slot.is_empty()
                    && expected_runtime == runtime_id
                    && expected_boot == boot_id
                    && expected_slot == slot
                    && authority_fence > old_fence
            }
            _ => false,
        }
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
    #[error("admitted deadline is outside the clock's range")]
    InvalidDeadline,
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
    pub(crate) async fn run<T, R: RollbackConfirmation>(
        &self,
        ctx: &OperationContext,
        phase_b: impl Future<Output = Result<T, PhaseBError>>,
        fence_and_confirm: impl AsyncFnOnce(&OperationContext) -> Result<Option<R>, ExecError>,
        commit_c: impl AsyncFnOnce(T) -> Result<Confirmed<()>, SandboxStoreError>,
        commit_r: impl AsyncFnOnce(R, RollbackCause) -> Result<Confirmed<()>, SandboxStoreError>,
    ) -> Result<Outcome, ExecError> {
        let deadline = ctx.lease.deadline_at_ms;
        let cause = if ctx.lease.phase == OpExecPhase::FencingRollback {
            None
        } else {
            let remaining_ms = deadline.saturating_sub((self.now_ms)());
            if remaining_ms <= 0 {
                Some(RollbackCause::Deadline)
            } else {
                let expires = Instant::now()
                    .checked_add(Duration::from_millis(remaining_ms as u64))
                    .ok_or(ExecError::InvalidDeadline)?;
                let effect = tokio::time::timeout_at(expires, phase_b).await;
                let now = (self.now_ms)();
                let within_budget = now < deadline && Instant::now() < expires;
                match effect {
                    Ok(Ok(output)) if within_budget => {
                        return Ok(outcome(commit_c(output).await?, Outcome::Published));
                    }
                    Ok(Err(PhaseBError::RetryAfter(delay))) if within_budget => {
                        let delay_ms = i64::try_from(delay.as_millis()).unwrap_or(i64::MAX);
                        let ready_at = now.saturating_add(delay_ms).min(deadline);
                        let result = self.persistence.schedule_retry(ctx, ready_at).await?;
                        return Ok(outcome(result, Outcome::RetryScheduled));
                    }
                    Ok(Err(PhaseBError::Fatal)) if within_budget => {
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
        let mut rollback = ctx.clone();
        rollback.lease.phase = OpExecPhase::FencingRollback;
        let action = rollback.quiescence_key();
        tracing::debug!(
            action_key = %action.as_str(),
            write_fence = rollback.lease.op_fence,
            owner_epoch = rollback.owner_epoch,
            runtime_generation = rollback.runtime_generation,
            ?cause,
            "Rollback fence confirmed"
        );
        let Some(confirmed) = fence_and_confirm(&rollback).await? else {
            tracing::debug!(action_key = %action.as_str(), "Rollback awaits quiescence");
            return Ok(Outcome::AwaitingQuiescence);
        };
        if !confirmed.proof().matches(&rollback) {
            return Err(ExecError::MismatchedProof);
        }
        let terminal = outcome(commit_r(confirmed, cause).await?, Outcome::RolledBack);
        tracing::debug!(action_key = %action.as_str(), ?terminal, "Rollback publication resolved");
        Ok(terminal)
    }
}

fn outcome(result: Confirmed<()>, applied: Outcome) -> Outcome {
    match result {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => applied,
        Confirmed::StaleFence => Outcome::StaleFence,
        Confirmed::Superseded => Outcome::Superseded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    struct ConfirmedRollback;

    #[async_trait::async_trait]
    impl TimeoutPersistence for ConfirmedRollback {
        async fn mark_fencing_rollback(
            &self,
            _: &OperationContext,
            cause: Option<RollbackCause>,
        ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
            assert_eq!(cause, None);
            Ok(Confirmed::Replayed(RollbackCause::Deadline))
        }

        async fn schedule_retry(
            &self,
            _: &OperationContext,
            _: i64,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("a fencing rollback cannot retry Phase B")
        }
    }

    fn slot_context() -> OperationContext {
        let mut lease = ActiveOpLease::successor(
            None,
            "stop-original".into(),
            MajorOpKind::StopAgent,
            "member-a".into(),
            0,
        )
        .unwrap();
        lease.phase = OpExecPhase::FencingRollback;
        OperationContext {
            sandbox_id: SandboxId("sbx-proof-fixture".into()),
            resource: OperationResource::Agent("agt-proof-fixture".into()),
            lease,
            owner_epoch: 2,
            runtime_generation: 9,
            attempt: 0,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: "runtime-retained".into(),
                boot_id: "boot-a".into(),
                slot: "slot-one".into(),
                authority_fence: 10,
            },
        }
    }

    fn slot_evidence(ctx: &OperationContext) -> QuiescenceEvidence {
        QuiescenceEvidence::AgentSlot {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().as_str().into(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            runtime_id: "runtime-retained".into(),
            boot_id: "boot-a".into(),
            slot: "slot-one".into(),
            authority_fence: 11,
            surviving_processes: 0,
        }
    }

    #[tokio::test]
    async fn old_zero_process_receipt_keeps_successor_rollback_pending() {
        let original = slot_context();
        let mut new_operation = original.clone();
        new_operation.lease = ActiveOpLease::successor(
            Some(&original.lease),
            "stop-successor".into(),
            MajorOpKind::StopAgent,
            original.lease.owner_member.clone(),
            100,
        )
        .unwrap();
        new_operation.lease.phase = OpExecPhase::FencingRollback;
        let mut new_generation = original.clone();
        new_generation.runtime_generation += 1;
        let mut new_boot = original.clone();
        if let QuiescenceTarget::AgentSlot { boot_id, .. } = &mut new_boot.quiescence_target {
            *boot_id = "boot-b".into();
        }
        let mut new_epoch = original.clone();
        new_epoch.owner_epoch += 1;
        let mut new_member = original.clone();
        new_member.lease = original.lease.take_over("member-b".into(), 5_001).unwrap();
        assert_ne!(new_member.lease.op_fence, original.lease.op_fence);
        assert_eq!(new_member.quiescence_key(), original.quiescence_key());
        let guard = FencedTimeoutGuard::new(&ConfirmedRollback, &|| 1);

        for successor in [
            new_operation,
            new_generation,
            new_boot,
            new_epoch,
            new_member,
        ] {
            let observation = slot_evidence(&original);
            let result = guard
                .run(
                    &successor,
                    async { panic!("Phase B cannot run after R1") },
                    async |ctx| Ok(QuiescenceProof::confirm(ctx, observation)),
                    async |()| panic!("Phase C cannot run after R1"),
                    async |_, _| panic!("R3 cannot consume the superseded observation"),
                )
                .await
                .unwrap();
            assert_eq!(result, Outcome::AwaitingQuiescence);
        }

        let observation = slot_evidence(&original);
        let result = guard
            .run(
                &original,
                async { panic!("Phase B cannot run after R1") },
                async |ctx| Ok(QuiescenceProof::confirm(ctx, observation)),
                async |()| panic!("Phase C cannot run after R1"),
                async |proof, cause| {
                    assert_eq!(cause, RollbackCause::Deadline);
                    assert!(matches!(
                        proof.observation(),
                        QuiescenceEvidence::AgentSlot {
                            authority_fence: 11,
                            surviving_processes: 0,
                            ..
                        }
                    ));
                    Ok(Confirmed::Applied(()))
                },
            )
            .await
            .unwrap();
        assert_eq!(result, Outcome::RolledBack);
    }
}
