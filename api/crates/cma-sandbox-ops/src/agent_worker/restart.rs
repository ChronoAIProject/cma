//! Reopen a retained conversation under its admitted runtime and current work lease.
use std::{
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_operation_runner::fenced_timeout::{
    restart_agent::{
        follow_restart_activation, release_restart_ready, restart_provider_result,
        restart_timeout_reached, ReleasedRestart,
    },
    restart_agent_rules::{
        restart_custody, restart_generation, restart_ready_action, restart_timer,
        RestartCustodyAction, RestartProviderNext, RestartReadyAction, RestartReadyWrite,
        RestartTimer,
    },
    Outcome, RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    agent_ownership::TrackedLifecycleLease,
    sandbox::{
        store::{AgentRestartSource, SandboxStoreError},
        Agent,
    },
};
use layer3_adapter::{
    wire::v4::RestartAgentRequest, AdapterCapabilities, AdapterError, AgentOpenRequest,
    ConversationChannel, ConversationInputSender, ConversationUpdate, RetainedChoiceRestore,
    RuntimeHandle, RuntimeStatus,
};

use super::{
    control_custody::{
        confirmed_control_lease, track_control_lease, wait_for_control_custody_loss,
    },
    control_effects::control_effect_refusal,
    restart_attempt::{select_restart_attempt, RestartAttempt},
    restart_attempt_rules::{restart_dispatch_route, RestartDispatch},
    restart_capabilities::restart_receiver_supports,
    restart_request::restart_request,
    restart_rules::{restart_cutoff_ms, restart_remaining_ms},
    restart_runtime::runtime_is_pinned,
    support::AgentContext,
};
use crate::runtime_mapping::runtime_options;

pub trait RestartPort: Sync {
    type Dispatch: Send + Sync;
    type Receipt: Send + Sync;
    type Attachment: Send + Sync;
    type ActivationError: Send;

    fn ownership(&self) -> Option<&layer2_core::agent_ownership::OwnershipCoordinator>;

    fn source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> impl Future<Output = Result<AgentRestartSource, SandboxStoreError>> + Send;

    fn context(
        &self,
        agent: &Agent,
    ) -> impl Future<Output = Result<AgentContext, SandboxStoreError>> + Send;

    fn pin(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        open: AgentOpenRequest,
    ) -> impl Future<Output = Result<Option<(Self::Dispatch, RestartAgentRequest)>, SandboxStoreError>>
           + Send;

    fn reserve_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: RollbackCause,
        context: &AgentContext,
        source: &AgentRestartSource,
    ) -> impl Future<Output = Result<Outcome, SandboxStoreError>> + Send;

    fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> impl Future<Output = Result<RuntimeStatus, AdapterError>> + Send;

    fn restart_and_attach(
        &self,
        agent: &Agent,
        context: &AgentContext,
        request: &RestartAgentRequest,
        pinned: &Self::Dispatch,
        updates: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> impl Future<Output = Result<(Self::Receipt, ConversationChannel), AdapterError>> + Send;

    fn capabilities(&self) -> AdapterCapabilities;

    fn attach(
        &self,
        agent: &Agent,
        source: &AgentRestartSource,
        generation: u64,
        fence: u64,
        input: ConversationInputSender,
        receiver: tokio::sync::mpsc::Receiver<ConversationUpdate>,
    ) -> Result<Self::Attachment, SandboxStoreError>;

    fn publish_ready(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        pinned: &Self::Dispatch,
        receipt: &Self::Receipt,
        timestamp: &str,
    ) -> impl Future<Output = Result<RestartReadyWrite, SandboxStoreError>> + Send;

    fn activate(&self, attachment: &Self::Attachment) -> Result<(), Self::ActivationError>;

    fn recover(&self, attachment: &Self::Attachment) -> impl Future<Output = ()> + Send;

    fn release(&self, attachment: &Self::Attachment);

    fn record_choices(
        &self,
        agent: &Agent,
        pinned: &Self::Dispatch,
        fence: u64,
        restored: RetainedChoiceRestore,
    ) -> impl Future<Output = ()> + Send;
}

// formal: blocked — Convert the SystemTime observation to a signed Unix timestamp or the original Conflict. | restart_attempt::numbered_restart_orders_pin_and_dispatch
fn current_time_ms() -> Result<i64, SandboxStoreError> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or(SandboxStoreError::Conflict)
}

// formal: core — Use the original Restart deadline and the Runner's fixed rollback headroom. | agent_worker::restart_rules::restart_cutoff_ms
fn restart_execution_cutoff_ms(lease: &ActiveOpLease) -> i64 {
    restart_cutoff_ms(lease.deadline_at_ms, RESTART_AGENT_ROLLBACK_HEADROOM_MS)
}

// formal: blocked — Run the original numbered Restart against the pinned Store and provider result, then publish or release its exact attachment. | Store and provider futures, registry locks and clocks | restart_dispatch_route, restart_custody, restart_generation, restart_ready_action | restart_attempt::numbered_restart_orders_pin_and_dispatch
pub async fn run_scoped_restart(
    port: &impl RestartPort,
    agent: &Agent,
    lease: &ActiveOpLease,
    open_timeout: Duration,
) -> Result<Outcome, SandboxStoreError> {
    // Loading the source, inspecting the runtime and pinning the dispatch
    // all consume the same worker lease as the restart itself.
    let tracked_lease = match track_control_lease(port.ownership(), &agent.id, agent.status, lease)
    {
        Ok(tracked) => tracked,
        Err(()) => return Ok(Outcome::StaleFence),
    };
    let source = port.source(agent, lease).await?;
    let context = port.context(agent).await?;
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent");
    let open = AgentOpenRequest::new(
        key.as_str(),
        runtime_options(agent, &context.sandbox, &context.worktree),
        Some(source.conversation_id.clone()),
    );
    let request = restart_request(agent, &source, lease, &open)
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let rollback_inline = async |cause, tracked: Option<Arc<TrackedLifecycleLease>>| {
        let current = confirmed_control_lease(tracked.as_deref(), lease)?;
        drop(tracked);
        port.reserve_rollback(agent, &current, cause, &context, &source)
            .await
    };
    let cutoff_ms = restart_execution_cutoff_ms(lease);
    let dispatch_lease = confirmed_control_lease(tracked_lease.as_deref(), lease)?;
    let pinned = port.pin(agent, &dispatch_lease, request, open).await?;
    let (dispatch, request, now_ms) =
        match restart_dispatch_route(pinned, current_time_ms(), cutoff_ms)? {
            RestartDispatch::Proceed {
                request: (dispatch, request),
                sampled_at_ms,
            } => (dispatch, request, sampled_at_ms),
            RestartDispatch::Rollback => {
                return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
            }
            RestartDispatch::Superseded => return Ok(Outcome::Superseded),
        };
    let timer = restart_timer(
        restart_remaining_ms(cutoff_ms, now_ms),
        open_timeout.as_nanos(),
    );
    let deadline_timeout = match timer {
        RestartTimer::ExecutionCutoff { remaining_ms } => Duration::from_millis(remaining_ms),
        RestartTimer::OpenTimeout => open_timeout,
    };
    let (updates, receiver) = tokio::sync::mpsc::channel(256);
    let effect = async {
        if !runtime_is_pinned(&context, source.runtime(), async {
            port.runtime_status(&context.runtime).await
        })
        .await
        {
            return Err(AdapterError::Unavailable(
                "retained Restart receiver is unavailable".into(),
            ));
        }
        port.restart_and_attach(agent, &context, &request, &dispatch, updates)
            .await
    };
    let wall_clock = || current_time_ms().unwrap_or(i64::MAX);
    let (acknowledgement, channel) = match select_restart_attempt(
        tokio::time::sleep(deadline_timeout),
        wait_for_control_custody_loss(tracked_lease.as_deref(), lease, &wall_clock),
        effect,
    )
    .await
    {
        RestartAttempt::TimerElapsed => {
            let reached_deadline = restart_timeout_reached(timer, cutoff_ms, current_time_ms)?;
            tracing::warn!(
                agent_id = %agent.id,
                operation_id = %lease.op_id,
                op_fence = lease.op_fence,
                reached_deadline,
                "RestartAgent attempt timed out"
            );
            if reached_deadline {
                return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
            }
            return Ok(Outcome::RetryScheduled);
        }
        RestartAttempt::CustodyLost(custody) => {
            let action = restart_custody(custody, current_time_ms()?, cutoff_ms);
            let (outcome, withdrawn) = match action {
                RestartCustodyAction::Rollback => {
                    tracing::warn!(
                        agent_id = %agent.id,
                        operation_id = %lease.op_id,
                        op_fence = lease.op_fence,
                        "RestartAgent custody ended at deadline; rolling back inline"
                    );
                    return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
                }
                RestartCustodyAction::StaleFence => (Outcome::StaleFence, true),
                RestartCustodyAction::Retry => (Outcome::RetryScheduled, false),
            };
            tracing::warn!(
                agent_id = %agent.id,
                operation_id = %lease.op_id,
                op_fence = lease.op_fence,
                withdrawn,
                "RestartAgent worker lease lost before deadline"
            );
            return Ok(outcome);
        }
        RestartAttempt::Provider(result) => {
            let observed = result.map_err(control_effect_refusal);
            match restart_provider_result(observed, cutoff_ms, current_time_ms)? {
                RestartProviderNext::Continue(result) => result,
                RestartProviderNext::StaleFence => return Ok(Outcome::StaleFence),
                RestartProviderNext::Superseded => return Ok(Outcome::Superseded),
                RestartProviderNext::Failure(failure) => {
                    let reached_deadline = failure.reached_cutoff;
                    tracing::warn!(
                        agent_id = %agent.id,
                        operation_id = %lease.op_id,
                        op_fence = lease.op_fence,
                        reached_deadline,
                        error = %failure.error,
                        "RestartAgent effect failed"
                    );
                    if reached_deadline {
                        return rollback_inline(RollbackCause::Deadline, tracked_lease).await;
                    }
                    return Ok(Outcome::RetryScheduled);
                }
            }
        }
    };
    let generation = restart_generation(agent.conversation.runtime_generation)
        .ok_or(SandboxStoreError::Conflict)?;
    if !restart_receiver_supports(port.capabilities(), &agent.capabilities) {
        return rollback_inline(RollbackCause::EffectRefused, tracked_lease).await;
    }
    let ready_lease = confirmed_control_lease(tracked_lease.as_deref(), lease)?;
    let restored_choices = channel.input.restored_choices();
    let attachment = port.attach(
        agent,
        &source,
        generation,
        lease.op_fence,
        channel.input,
        receiver,
    )?;
    let observed = port
        .publish_ready(
            agent,
            &ready_lease,
            &dispatch,
            &acknowledgement,
            &layer2_core::now_rfc3339(),
        )
        .await;
    match restart_ready_action(observed) {
        RestartReadyAction::Activate => {
            let activated = port.activate(&attachment);
            follow_restart_activation(
                activated,
                || port.recover(&attachment),
                || port.record_choices(agent, &dispatch, lease.op_fence, restored_choices),
            )
            .await;
            Ok(Outcome::Published)
        }
        RestartReadyAction::Release(pending) => {
            match release_restart_ready(
                pending,
                cutoff_ms,
                || port.release(&attachment),
                current_time_ms,
            )? {
                ReleasedRestart::StaleFence => Ok(Outcome::StaleFence),
                ReleasedRestart::Superseded => Ok(Outcome::Superseded),
                ReleasedRestart::RollbackAtCutoff => {
                    rollback_inline(RollbackCause::Deadline, tracked_lease).await
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    #[test]
    fn restart_retry_cannot_extend_the_original_deadline() {
        let mut lease = ActiveOpLease::successor(
            None,
            "restart".into(),
            MajorOpKind::RestartAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        lease.lease_until_ms = 90_000;
        let cutoff = restart_execution_cutoff_ms(&lease);
        assert_eq!(cutoff, 45_000 - RESTART_AGENT_ROLLBACK_HEADROOM_MS);
        assert_eq!(restart_remaining_ms(cutoff, cutoff - 250), 250);
        assert_eq!(restart_remaining_ms(cutoff, cutoff), 0);
    }

    #[tokio::test]
    async fn restart_custody_wait_expires_when_untracked() {
        let mut lease = ActiveOpLease::successor(
            None,
            "restart".into(),
            MajorOpKind::RestartAgent,
            "worker".into(),
            0,
        )
        .unwrap();
        lease.lease_until_ms = 5_000;
        let loss = wait_for_control_custody_loss(None, &lease, &|| 5_000).await;
        assert_eq!(
            loss,
            cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss::Expired
        );
    }
}
