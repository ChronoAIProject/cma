//! The pre-dispatch portion of an admitted Workspace initialization attempt.

use crate::fenced_timeout::rollback_phase;
use cma_operation::attempt::{
    effect_budget, effect_opening, prepared_effect, EffectBudget, EffectOpening, PreparedEffect,
};
use cma_sandbox_domain::lease::OpExecPhase;
use std::{future::Future, time::Duration};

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
