//! The pre-dispatch portion of an admitted Workspace initialization attempt.

use crate::fenced_timeout::rollback_phase;
use cma_operation::attempt::{
    effect_budget, effect_opening, prepared_effect, EffectBudget, EffectOpening, PreparedEffect,
};
use cma_sandbox_domain::{
    lease::{budget_seconds, MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};
use std::{future::Future, time::Duration};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attempt_spec.rs");

/// Rule — A Workspace initialization request belongs to a Preparing Workspace under CreateWorkspace custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialization_request_result(status, kind, result)))]
pub fn initialization_request_allowed(status: WorkspaceStatus, kind: MajorOpKind) -> bool {
    matches!(status, WorkspaceStatus::Preparing) && matches!(kind, MajorOpKind::CreateWorkspace)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupTimeouts {
    pub command_seconds: u64,
    pub total_seconds: u64,
}

/// Rule — Cap each setup limit independently using the admitted operation’s own budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_timeouts_result(kind, command_seconds, total_seconds, result)))]
pub fn setup_timeouts(
    kind: MajorOpKind,
    command_seconds: u64,
    total_seconds: u64,
) -> SetupTimeouts {
    let budget = budget_seconds(kind);
    SetupTimeouts {
        command_seconds: if command_seconds < budget {
            command_seconds
        } else {
            budget
        },
        total_seconds: if total_seconds < budget {
            total_seconds
        } else {
            budget
        },
    }
}

/// The current store and runtime operations for one initialization attempt.
pub trait InitializationPort: Sync {
    type Target: Send;
    type Reply: Send;
    type Refusal: Send;
    type Error: Send;

    fn sample_budget(&self) -> Option<Duration>;
    fn transfer_prepared(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn resolve_target(
        &self,
    ) -> impl Future<Output = Result<Result<Self::Target, Self::Refusal>, Self::Error>> + Send;
    fn pin_target(
        &self,
        target: &Self::Target,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn send(
        &self,
        target: Self::Target,
        budget: Duration,
    ) -> impl Future<Output = Result<Option<Self::Reply>, Self::Error>> + Send;
}

/// The effects completed before publication, or the exact reason dispatch stopped.
pub enum InitializationAttempt<Reply, Refusal> {
    WaitForCleanup,
    FenceExpired,
    Prepared,
    TargetRefused(Refusal),
    Dispatched(Reply),
}

// formal: blocked — Apply effect_opening, effect_budget and prepared_effect to the async port observations. Pin before the second clock sample and send only with its budget. | workspace_attempt::initialization_keeps_the_effect_order_and_exact_second_budget
pub async fn prepare_initialization<P: InitializationPort>(
    port: &P,
    phase: OpExecPhase,
) -> Result<InitializationAttempt<P::Reply, P::Refusal>, P::Error> {
    use InitializationAttempt::*;

    if effect_opening(rollback_phase(phase)) == EffectOpening::WaitForCleanup {
        return Ok(WaitForCleanup);
    }
    if effect_budget(port.sample_budget()) == EffectBudget::FenceExpired {
        return Ok(FenceExpired);
    }
    if prepared_effect(port.transfer_prepared().await?) == PreparedEffect::Settled {
        return Ok(Prepared);
    }
    let target = match port.resolve_target().await? {
        Ok(target) => target,
        Err(reason) => return Ok(TargetRefused(reason)),
    };
    port.pin_target(&target).await?;
    let EffectBudget::Proceed(budget) = effect_budget(port.sample_budget()) else {
        return Ok(FenceExpired);
    };
    match port.send(target, budget).await? {
        Some(reply) => Ok(Dispatched(reply)),
        None => Ok(FenceExpired),
    }
}

/// Rule — Retry a runtime inspection failure unless it already conclusively reports retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_retry_result(class, retryable, result)))]
pub fn inspection_retry(class: &str, retryable: bool) -> bool {
    retryable || class != "workspace_parent_retired"
}
