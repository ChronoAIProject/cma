//! Timeout fencing shared by Sandbox, Workspace, and Agent operations.

use std::{future::Future, time::Duration};

pub(crate) use cma_operation_runner::fenced_timeout::START_AGENT_ROLLBACK_HEADROOM_MS;
use cma_operation_runner::fenced_timeout::{
    effect_deadline, phase_b_action, phase_b_budget_ms, retry_timestamp,
    rollback_authority_matches, rollback_cause_applies, rollback_phase,
    rollback_target_is_quiescent, wall_budget_open, PhaseBAction, RollbackAllocation,
    RollbackAuthority, RollbackCauseKind, RollbackFinality, RollbackReceiver, RollbackResource,
};
use cma_operation_runner::receiver::{
    ReceiverClaim, ReceiverIdentity, ReceiverQuiescence, ReceiverResource,
};
use layer2_core::operation_keys::{DerivedOpKey, DeterministicKeyTree};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::SandboxId;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OperationResource {
    Sandbox,
    #[cfg(test)]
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
    // formal: core — Pass both observed claim frames to the runner's renewal check. | receiver::receiver_operation_renews
    pub(crate) fn renews_receiver_operation(&self, earlier: &Self) -> bool {
        cma_operation_runner::receiver::receiver_operation_renews(
            self.receiver_claim(),
            earlier.receiver_claim(),
        )
    }

    // formal: no decision — Borrow each discriminant and field of the persisted claim frame.
    pub(crate) fn receiver_claim(&self) -> ReceiverClaim<'_> {
        let resource = match &self.resource {
            OperationResource::Sandbox => ReceiverResource::Sandbox,
            #[cfg(test)]
            OperationResource::Workspace(id) => ReceiverResource::Workspace(id),
            OperationResource::Agent(id) => ReceiverResource::Agent(id),
        };
        let target = match &self.quiescence_target {
            QuiescenceTarget::Allocation {
                allocation_id,
                claim,
                controller,
            } => ReceiverQuiescence::Allocation {
                id: allocation_id,
                claim: claim
                    .as_ref()
                    .map(|version| (version.uid.as_str(), version.resource_version.as_str())),
                controller: controller
                    .as_ref()
                    .map(|version| (version.uid.as_str(), version.resource_version.as_str())),
            },
            QuiescenceTarget::AgentSlot {
                runtime_id,
                boot_id,
                slot,
                authority_fence,
            } => ReceiverQuiescence::AgentSlot {
                runtime: runtime_id,
                boot: boot_id,
                slot,
                fence: *authority_fence,
            },
            QuiescenceTarget::RetainedRuntime {
                runtime_id,
                boot_id,
                home_identity,
            } => ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
                runtime: runtime_id,
                boot: boot_id,
                home: home_identity,
            }),
        };
        ReceiverClaim {
            sandbox: self.sandbox_id.as_str(),
            resource,
            target,
            lease: &self.lease,
            epoch: self.owner_epoch,
            generation: self.runtime_generation,
            attempt: self.attempt,
        }
    }

    // formal: no decision — Project the exact resource tag into the generic rollback rule.
    fn rollback_resource(&self) -> RollbackResource {
        match &self.resource {
            OperationResource::Sandbox => RollbackResource::Sandbox,
            #[cfg(test)]
            OperationResource::Workspace(_) => RollbackResource::Workspace,
            OperationResource::Agent(_) => RollbackResource::Agent,
        }
    }

    pub(crate) fn resource_id(&self) -> &str {
        match &self.resource {
            OperationResource::Sandbox => self.sandbox_id.as_str(),
            #[cfg(test)]
            OperationResource::Workspace(id) => id,
            OperationResource::Agent(id) => id,
        }
    }

    pub(crate) fn keys(&self) -> DeterministicKeyTree {
        self.lease.effect_keys(self.resource_id())
    }

    pub(crate) fn quiescence_key(&self) -> DerivedOpKey {
        let action = match self.quiescence_target {
            QuiescenceTarget::Allocation { .. } => "rollback.fence_allocation",
            QuiescenceTarget::AgentSlot { .. } => "rollback.fence_agent_slot",
            QuiescenceTarget::RetainedRuntime { .. } => "rollback.fence_runtime_transition",
        };
        self.keys().supervisor_operation_key(action)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProviderObjectVersion {
    pub uid: String,
    pub resource_version: String,
}

impl ProviderObjectVersion {
    // formal: no decision — Borrow the UID and resource version of this provider object.
    fn identity(&self) -> (&str, &str) {
        (&self.uid, &self.resource_version)
    }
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
    RetainedRuntime {
        runtime_id: String,
        boot_id: String,
        home_identity: String,
    },
}

/// Identity confirmed by the effect receipt and bound to its observation.
#[cfg_attr(test, derive(Clone))]
#[derive(Debug, Serialize)]
pub(crate) struct QuiescenceAuthority {
    /// Action ID echoed by the authenticated receipt.
    pub action_key: String,
    pub runtime_generation: u64,
    pub owner_member: String,
    pub owner_epoch: u64,
}

/// Facts observed after the external fence took effect on the recorded target.
#[cfg_attr(test, derive(Clone))]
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
    RetainedRuntime {
        authority: QuiescenceAuthority,
        runtime_id: String,
        boot_id: String,
        home_identity: String,
        suspend_dispatch_closed: bool,
        original_runtime_ready: bool,
    },
}

#[cfg_attr(test, derive(Clone))]
#[derive(Debug)]
pub(crate) struct QuiescenceProof(QuiescenceEvidence);

pub(crate) trait RollbackConfirmation {
    fn matches(&self, context: &OperationContext) -> bool;
}

impl RollbackConfirmation for QuiescenceProof {
    fn matches(&self, context: &OperationContext) -> bool {
        QuiescenceProof::matches(self, context)
    }
}

impl<T> RollbackConfirmation for (QuiescenceProof, T) {
    fn matches(&self, context: &OperationContext) -> bool {
        self.0.matches(context)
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

    // formal: blocked — The legacy ActiveOpLease and serialized evidence provide the rollback phase, key, and target projections. | rollback_proof_preserves_provider_object_roles_and_phase
    pub(crate) fn matches(&self, ctx: &OperationContext) -> bool {
        let action = rollback_phase(ctx.lease.phase).then(|| ctx.quiescence_key());
        let expected = action.as_ref().map(|key| RollbackAuthority {
            action_key: key.as_str(),
            runtime_generation: ctx.runtime_generation,
            owner_member: &ctx.lease.owner_member,
            owner_epoch: ctx.owner_epoch,
        });
        let observed = match self.observation() {
            QuiescenceEvidence::Allocation { authority, .. }
            | QuiescenceEvidence::AgentSlot { authority, .. }
            | QuiescenceEvidence::RetainedRuntime { authority, .. } => authority,
        };
        if !rollback_authority_matches(
            ctx.lease.phase,
            expected,
            RollbackAuthority {
                action_key: &observed.action_key,
                runtime_generation: observed.runtime_generation,
                owner_member: &observed.owner_member,
                owner_epoch: observed.owner_epoch,
            },
        ) {
            return false;
        }
        let facts = match (&ctx.quiescence_target, self.observation()) {
            (
                QuiescenceTarget::Allocation {
                    allocation_id,
                    claim,
                    controller,
                },
                QuiescenceEvidence::Allocation {
                    target:
                        QuiescenceTarget::Allocation {
                            allocation_id: observed_id,
                            claim: observed_claim,
                            controller: observed_controller,
                        },
                    late_requests_fenced,
                    inventory_complete,
                    surviving_pods,
                    ..
                },
            ) => RollbackFinality::Allocation {
                expected: RollbackAllocation {
                    allocation_id,
                    claim: claim.as_ref().map(ProviderObjectVersion::identity),
                    controller: controller.as_ref().map(ProviderObjectVersion::identity),
                },
                observed: RollbackAllocation {
                    allocation_id: observed_id,
                    claim: observed_claim.as_ref().map(ProviderObjectVersion::identity),
                    controller: observed_controller
                        .as_ref()
                        .map(ProviderObjectVersion::identity),
                },
                late_requests_fenced: *late_requests_fenced,
                inventory_complete: *inventory_complete,
                surviving_pods: *surviving_pods,
            },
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
                    surviving_processes,
                    ..
                },
            ) => RollbackFinality::AgentSlot {
                expected: RollbackReceiver {
                    runtime_id: expected_runtime,
                    boot_id: expected_boot,
                    scope_id: expected_slot,
                },
                observed: RollbackReceiver {
                    runtime_id,
                    boot_id,
                    scope_id: slot,
                },
                old_fence: *old_fence,
                new_fence: *authority_fence,
                surviving_processes: *surviving_processes,
            },
            (
                QuiescenceTarget::RetainedRuntime {
                    runtime_id: expected_runtime,
                    boot_id: expected_boot,
                    home_identity: expected_home,
                },
                QuiescenceEvidence::RetainedRuntime {
                    runtime_id,
                    boot_id,
                    home_identity,
                    suspend_dispatch_closed,
                    original_runtime_ready,
                    ..
                },
            ) => RollbackFinality::RetainedRuntime {
                expected: RollbackReceiver {
                    runtime_id: expected_runtime,
                    boot_id: expected_boot,
                    scope_id: expected_home,
                },
                observed: RollbackReceiver {
                    runtime_id,
                    boot_id,
                    scope_id: home_identity,
                },
                resource: ctx.rollback_resource(),
                operation: ctx.lease.op_kind,
                suspend_dispatch_closed: *suspend_dispatch_closed,
                original_runtime_ready: *original_runtime_ready,
            },
            _ => return false,
        };
        rollback_target_is_quiescent(facts)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RollbackCause {
    Deadline,
    EffectRefused,
    CreateCredentialExpiry,
}

impl RollbackCause {
    // formal: core — Project the stored disposition into the runner's rollback vocabulary. | fenced_timeout::rollback_cause_applies
    pub(crate) fn applies_to(self, ctx: &OperationContext) -> bool {
        let cause = match self {
            Self::Deadline => RollbackCauseKind::Deadline,
            Self::EffectRefused => RollbackCauseKind::EffectRefused,
            Self::CreateCredentialExpiry => RollbackCauseKind::CreateCredentialExpiry,
        };
        rollback_cause_applies(cause, ctx.rollback_resource(), ctx.lease.op_kind)
    }
}

pub(crate) type PhaseBError = cma_operation_runner::fenced_timeout::PhaseBError<Duration, Instant>;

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
    async fn refresh_incarnation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(Some(ctx.clone()))
    }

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

    /// Arm a local delayed wake hint after `schedule_retry` commits.
    fn arm_retry_wake(&self, _wake_at: Instant, _ready_at_ms: i64) {}
}

/// Headroom reserved inside RestartAgent's hard deadline for inline rollback.
pub(crate) const RESTART_AGENT_ROLLBACK_HEADROOM_MS: i64 = 4_000;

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
    // formal: blocked — Tokio measures the attempt, and async store and provider ports carry out the selected action. | phase_b_at_the_wall_deadline_keeps_custody_loss_ahead_of_rollback
    pub(crate) async fn run<T, R: RollbackConfirmation>(
        &self,
        ctx: &OperationContext,
        phase_b: impl Future<Output = Result<T, PhaseBError>>,
        fence_and_confirm: impl AsyncFnOnce(&OperationContext) -> Result<Option<R>, ExecError>,
        commit_c: impl AsyncFnOnce(T) -> Result<Confirmed<()>, SandboxStoreError>,
        commit_r: impl AsyncFnOnce(R, RollbackCause) -> Result<Confirmed<()>, SandboxStoreError>,
    ) -> Result<Outcome, ExecError> {
        let deadline = effect_deadline(ctx.lease.op_kind, ctx.lease.deadline_at_ms);
        let cause = 'rollback: {
            if rollback_phase(ctx.lease.phase) {
                break 'rollback None;
            }
            let Some(remaining_ms) = phase_b_budget_ms((self.now_ms)(), deadline) else {
                break 'rollback Some(RollbackCause::Deadline);
            };
            let expires = Instant::now()
                .checked_add(Duration::from_millis(remaining_ms))
                .ok_or(ExecError::InvalidDeadline)?;
            let effect = tokio::time::timeout_at(expires, phase_b).await;
            let now = (self.now_ms)();
            let local_remaining_ns = wall_budget_open(now, deadline)
                .then(|| expires.saturating_duration_since(Instant::now()).as_nanos());
            let ms = |duration: Duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
            let (ready_at, class) =
                match phase_b_action(effect.ok(), now, deadline, local_remaining_ns) {
                    PhaseBAction::Superseded => return Ok(Outcome::Superseded),
                    PhaseBAction::Publish(output) => {
                        return Ok(outcome(
                            constructed(|| commit_c(output)).await?,
                            Outcome::Published,
                        ));
                    }
                    PhaseBAction::RetainedRuntimeUnverified => {
                        return Err(SandboxStoreError::RetainedRuntimeUnverified.into());
                    }
                    PhaseBAction::CreateCredentialExpiry => {
                        break 'rollback Some(RollbackCause::CreateCredentialExpiry);
                    }
                    PhaseBAction::EffectRefused => {
                        break 'rollback Some(RollbackCause::EffectRefused)
                    }
                    PhaseBAction::Deadline => break 'rollback Some(RollbackCause::Deadline),
                    PhaseBAction::RetryAfter(delay) => {
                        (retry_timestamp(now, ms(delay), 0, deadline), None)
                    }
                    PhaseBAction::RetryNativeHomeAt { ready_at, class } => {
                        let obs = Instant::now();
                        let at = retry_timestamp(
                            now,
                            ms(ready_at.saturating_duration_since(obs)),
                            ms(obs.saturating_duration_since(ready_at)),
                            deadline,
                        );
                        (at, class)
                    }
                };
            let Some(current) = self.persistence.refresh_incarnation(ctx).await? else {
                return Ok(Outcome::Superseded);
            };
            let scheduled = self.persistence.schedule_retry(&current, ready_at).await?;
            if matches!(scheduled, Confirmed::Applied(()) | Confirmed::Replayed(())) {
                native_retry_published(class);
                let wait =
                    Duration::from_millis(ready_at.saturating_sub((self.now_ms)()).max(0) as u64);
                if let Some(wake) = Instant::now().checked_add(wait) {
                    self.persistence.arm_retry_wake(wake, ready_at);
                }
            }
            return Ok(outcome(scheduled, Outcome::RetryScheduled));
        };
        let Some(current) = self.persistence.refresh_incarnation(ctx).await? else {
            return Ok(Outcome::Superseded);
        };
        let cause = match self
            .persistence
            .mark_fencing_rollback(&current, cause)
            .await?
        {
            Confirmed::Applied(cause) | Confirmed::Replayed(cause) => cause,
            Confirmed::StaleFence => return Ok(Outcome::StaleFence),
            Confirmed::Superseded => return Ok(Outcome::Superseded),
        };
        let mut rollback = current;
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
        let Some(confirmed) = constructed(|| fence_and_confirm(&rollback)).await? else {
            tracing::debug!(action_key = %action.as_str(), "Rollback awaits quiescence");
            return Ok(Outcome::AwaitingQuiescence);
        };
        let Some(current) = self.persistence.refresh_incarnation(&rollback).await? else {
            return Ok(Outcome::Superseded);
        };
        if !confirmed.matches(&current) {
            return Err(ExecError::MismatchedProof);
        }
        let terminal = outcome(
            constructed(|| commit_r(confirmed, cause)).await?,
            Outcome::RolledBack,
        );
        tracing::debug!(action_key = %action.as_str(), ?terminal, "Rollback publication resolved");
        Ok(terminal)
    }
}

pub(super) fn native_retry_published(class: Option<&'static str>) {
    if let Some(class) = class {
        metrics::counter!("cma_native_create_readiness_retry_total", "class" => class).increment(1);
        tracing::info!(
            class,
            "Initial native readiness retry published; original Claim retained"
        );
    }
}

/// Build a child future in this synchronous frame and box it. The awaiting
/// async frame then holds only the box; constructing the child inline would
/// keep its by-value construction temporaries in that frame while it polls.
pub(crate) fn constructed<F: Future>(child: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(child())
}

fn outcome(result: Confirmed<()>, applied: Outcome) -> Outcome {
    match result {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => applied,
        Confirmed::StaleFence => Outcome::StaleFence,
        Confirmed::Superseded => Outcome::Superseded,
    }
}
