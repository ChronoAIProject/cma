//! Drive an admitted Workspace initialization attempt through settlement.

use super::runtime::{classify_runtime_initialization, RuntimeReply};
use crate::fenced_timeout::rollback_phase;
use cma_operation::attempt::{
    effect_budget, effect_opening, prepared_effect, EffectBudget, EffectOpening, PreparedEffect,
};
use cma_operation::outcome::{construction_input, initialization_publication, Publication};
use cma_runtime_wire::wire::v4::{InitializeWorkspaceRequest, InitializeWorkspaceResponse};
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

    fn sample_budget(&self) -> Result<Option<Duration>, Self::Error>;
    fn transfer_prepared(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn resolve_target(
        &self,
    ) -> impl Future<Output = Result<Result<Self::Target, Self::Refusal>, Self::Error>> + Send;
    fn pin_target(
        &self,
        target: &Self::Target,
    ) -> impl Future<Output = Result<InitializationPin<()>, Self::Error>> + Send;
    fn send(
        &self,
        target: Self::Target,
        budget: Duration,
    ) -> impl Future<Output = Result<Option<Self::Reply>, Self::Error>> + Send;
}

/// The result of a read or pin within the admitted initialization target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InitializationPin<T> {
    Proceed(T),
    FenceExpired,
}

// Rule — The pin may proceed only with the exact observed budget. A genuine elapsed budget fences; a sampling error is returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialization_pin_budget_result(observed, result)))]
pub fn initialization_pin_budget<B, E>(
    observed: Result<Option<B>, E>,
) -> Result<InitializationPin<B>, E> {
    match observed {
        Ok(Some(budget)) => Ok(InitializationPin::Proceed(budget)),
        Ok(None) => Ok(InitializationPin::FenceExpired),
        Err(error) => Err(error),
    }
}

/// The effects completed before publication, or the exact reason dispatch stopped.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitializationAttempt<Reply, Refusal> {
    WaitForCleanup,
    FenceExpired,
    Prepared,
    TargetRefused(Refusal),
    Dispatched(Reply),
}

/// Rule — A resolved target is the only target to pin. A refusal ends the attempt with its original reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialization_target_action_result(observed, result)))]
pub fn initialization_target_action<Target, Reply, Refusal>(
    observed: Result<Target, Refusal>,
) -> Result<Target, InitializationAttempt<Reply, Refusal>> {
    match observed {
        Ok(target) => Ok(target),
        Err(refusal) => Err(InitializationAttempt::TargetRefused(refusal)),
    }
}

/// Rule — A send with a reply advances with that reply. A send with no reply leaves the attempt fenced out.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialization_send_action_result(observed, result)))]
pub fn initialization_send_action<Reply, Refusal>(
    observed: Option<Reply>,
) -> InitializationAttempt<Reply, Refusal> {
    match observed {
        Some(reply) => InitializationAttempt::Dispatched(reply),
        None => InitializationAttempt::FenceExpired,
    }
}

// formal: blocked — The async ports observe and apply effect_opening, effect_budget, prepared_effect, initialization_target_action and initialization_send_action. Pin before the second clock sample and send only with its budget. A failed sample or pin returns without fencing; only a genuine elapsed observation fences. | workspace_attempt::initialization_keeps_the_effect_order_and_exact_second_budget
pub async fn prepare_initialization<P: InitializationPort>(
    port: &P,
    phase: OpExecPhase,
) -> Result<InitializationAttempt<P::Reply, P::Refusal>, P::Error> {
    use InitializationAttempt::*;

    if effect_opening(rollback_phase(phase)) == EffectOpening::WaitForCleanup {
        return Ok(WaitForCleanup);
    }
    if effect_budget(port.sample_budget()?) == EffectBudget::FenceExpired {
        return Ok(FenceExpired);
    }
    if prepared_effect(port.transfer_prepared().await?) == PreparedEffect::Settled {
        return Ok(Prepared);
    }
    let target = match initialization_target_action(port.resolve_target().await?) {
        Ok(target) => target,
        Err(refused) => return Ok(refused),
    };
    match port.pin_target(&target).await? {
        InitializationPin::Proceed(()) => {}
        InitializationPin::FenceExpired => return Ok(FenceExpired),
    }
    let EffectBudget::Proceed(budget) = effect_budget(port.sample_budget()?) else {
        return Ok(FenceExpired);
    };
    Ok(initialization_send_action(port.send(target, budget).await?))
}

/// A reply and the context needed to apply its disposition to the same claim.
pub struct InitializationReply<Context, Error> {
    pub context: Context,
    pub request: InitializeWorkspaceRequest,
    pub reply: Result<InitializeWorkspaceResponse, Error>,
}

/// Apply each settlement effect to the claim used for the attempt.
pub trait InitializationSettlement: InitializationPort {
    type Context: Send;
    type ReplyError: Send;
    type Workspace: Send;

    fn observe(&self, reply: Self::Reply) -> InitializationReply<Self::Context, Self::ReplyError>;
    fn workspace_fields(&self) -> (&str, &str, &str);
    fn reply_error<'a>(&self, error: &'a Self::ReplyError) -> RuntimeReply<'a>;
    fn construct(
        &self,
        receipt: InitializeWorkspaceResponse,
    ) -> Result<Self::Workspace, Self::Error>;
    fn conflict(&self) -> Self::Error;
    fn wait_for_cleanup(self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn fence_expired(self) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn target_refused(
        self,
        refusal: Self::Refusal,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn publish_discard(
        self,
        context: Self::Context,
        error: Self::ReplyError,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn publish_ready(
        self,
        context: Self::Context,
        workspace: Self::Workspace,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn retry_unavailable(
        self,
        context: Self::Context,
        error: Self::ReplyError,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn retry_invalid_receipt(
        self,
        context: Self::Context,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

// formal: blocked — The async port executes prepare_initialization, classify_runtime_initialization, construction_input and initialization_publication in order and applies the selected effect. A failed construction stops before publication or retry. | workspace_attempt::initialization_applies_one_settlement_after_dispatch
pub async fn run_initialization<P: InitializationSettlement>(
    port: P,
    phase: OpExecPhase,
) -> Result<(), P::Error> {
    let dispatched = match prepare_initialization(&port, phase).await? {
        InitializationAttempt::WaitForCleanup => return port.wait_for_cleanup().await,
        InitializationAttempt::FenceExpired => return port.fence_expired().await,
        InitializationAttempt::Prepared => return Ok(()),
        InitializationAttempt::TargetRefused(refusal) => return port.target_refused(refusal).await,
        InitializationAttempt::Dispatched(reply) => reply,
    };
    let InitializationReply {
        context,
        request,
        reply,
    } = port.observe(dispatched);
    let evidence = match &reply {
        Ok(receipt) => RuntimeReply::Receipt(receipt.reply_evidence()),
        Err(error) => port.reply_error(error),
    };
    let (id, name, path) = port.workspace_fields();
    let outcome =
        classify_runtime_initialization(request.request_identity(), id, name, path, evidence);
    let constructed = match construction_input(outcome, reply) {
        Ok(Some(receipt)) => Ok(Some(port.construct(receipt)?)),
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    };
    match initialization_publication(outcome, constructed) {
        Publication::Conflict => Err(port.conflict()),
        Publication::Discard(error) => port.publish_discard(context, error).await,
        Publication::Ready(workspace) => port.publish_ready(context, workspace).await,
        Publication::RetryUnavailable(error) => port.retry_unavailable(context, error).await,
        Publication::RetryInvalidReceipt => port.retry_invalid_receipt(context).await,
    }
}

/// Rule — Retry a runtime inspection failure unless it already conclusively reports retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_retry_result(class, retryable, result)))]
pub fn inspection_retry(class: &str, retryable: bool) -> bool {
    retryable || class != "workspace_parent_retired"
}
