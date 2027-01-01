//! Finish a numbered Restart rollback under its original runtime and claim.
use std::{sync::Arc, time::Duration};

use cma_operation_runner::fenced_timeout::{
    Confirmed, Outcome, RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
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
    wire::v4::{StopAgentRequest, StopAgentResponse},
    AdapterError, RuntimeHandle,
};

use super::{
    restart_request::{restart_rollback_request, rollback_target_matches, runtime_identity},
    restart_rules::{
        restart_reservation_retry, restart_rollback_reservation, restart_rollback_stop_result,
        restart_stop_window, RestartReservationRetry, RestartRollbackStop, RestartStopWindow,
    },
    support::AgentContext,
};

#[async_trait::async_trait]
pub trait RestartRollbackPort: Sync {
    type Receipt: Send;

    async fn reserve(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<Option<ActiveOpLease>>, SandboxStoreError>;

    async fn server_now(&self) -> Result<i64, SandboxStoreError>;

    fn track(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()>;

    async fn source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError>;

    async fn context(&self, agent: &Agent) -> Result<AgentContext, SandboxStoreError>;

    fn wall_now(&self) -> Result<i64, SandboxStoreError>;

    fn confirm(
        &self,
        tracked: Option<&TrackedLifecycleLease>,
        lease: &ActiveOpLease,
    ) -> Result<ActiveOpLease, SandboxStoreError>;

    async fn stop(
        &self,
        runtime: &RuntimeHandle,
        request: &StopAgentRequest,
    ) -> layer3_adapter::Result<StopAgentResponse>;

    fn note_waiting(&self, agent: &Agent, lease: &ActiveOpLease, error: Option<AdapterError>);

    fn prove(
        &self,
        request: &StopAgentRequest,
        reply: StopAgentResponse,
    ) -> Result<Self::Receipt, SandboxStoreError>;

    async fn finish(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        receipt: &Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError>;
}

// formal: blocked — Reserve the exact numbered rollback. Read the server clock and repeat once only on the checked Deadline skew. | Store futures and Tokio timer | restart_reservation_retry, restart_rollback_reservation | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
pub async fn reserve_restart_rollback<P: RestartRollbackPort>(
    port: &P,
    agent: &Agent,
    lease: &ActiveOpLease,
    cause: RollbackCause,
    existing: Option<(&AgentContext, &AgentRestartSource)>,
    open_timeout: Duration,
) -> Result<Outcome, SandboxStoreError> {
    let mut result = port.reserve(agent, lease, Some(cause)).await?;
    let superseded = matches!(result, Confirmed::Superseded);
    let retry = |clock| {
        restart_reservation_retry(
            cause,
            superseded,
            lease.deadline_at_ms,
            RESTART_AGENT_ROLLBACK_HEADROOM_MS,
            clock,
        )
    };
    if retry(None) == RestartReservationRetry::ReadStoreClock {
        let server_now = port.server_now().await?;
        if let RestartReservationRetry::Wait(wait_ms) = retry(Some(server_now)) {
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            result = port.reserve(agent, lease, Some(cause)).await?;
        }
    }
    let rollback = match restart_rollback_reservation(result) {
        Ok(Some(lease)) => lease,
        Ok(None) => return Err(SandboxStoreError::Conflict),
        Err(outcome) => return Ok(outcome),
    };
    let mut rolling_back = agent.clone();
    rolling_back.hydrate_operation_lease(Some(rollback.clone()));
    execute_restart_rollback(
        port,
        &rolling_back,
        &rollback,
        existing,
        false,
        open_timeout,
    )
    .await
}

// formal: blocked — Keep the original source and confirmation order through provider Stop and final Store settlement. | Store and Adapter futures, live custody, wall clock and Tokio timeout | restart_stop_window, restart_rollback_target_matches, restart_rollback_stop_result | scoped_agent_control::restart_rollback_replays_one_deadline_reservation_and_settles
pub async fn execute_restart_rollback<P: RestartRollbackPort>(
    port: &P,
    agent: &Agent,
    lease: &ActiveOpLease,
    existing: Option<(&AgentContext, &AgentRestartSource)>,
    needs_reservation: bool,
    open_timeout: Duration,
) -> Result<Outcome, SandboxStoreError> {
    let tracked = match port.track(agent, lease) {
        Ok(tracked) => tracked,
        Err(()) => return Ok(Outcome::StaleFence),
    };
    let loaded_source;
    let loaded_context;
    let (context, source) = match existing {
        Some(pair) => pair,
        None => {
            loaded_source = port.source(agent, lease).await?;
            loaded_context = port.context(agent).await?;
            (&loaded_context, &loaded_source)
        }
    };
    let pin = runtime_identity(source.runtime());
    if !rollback_target_matches(&context.sandbox, context.worktree.revision, source, &pin) {
        return Ok(Outcome::Superseded);
    }
    if needs_reservation {
        let current = port.confirm(tracked.as_deref(), lease)?;
        let reservation = port.reserve(agent, &current, None).await?;
        if let Err(outcome) = restart_rollback_reservation(reservation) {
            return Ok(outcome);
        }
    }
    let request = restart_rollback_request(agent, lease, pin)?;
    let now_ms = port.wall_now()?;
    let current = port.confirm(tracked.as_deref(), lease)?;
    let timeout = match restart_stop_window(current.lease_until_ms, now_ms, open_timeout.as_nanos())
    {
        RestartStopWindow::AwaitQuiescence => return Ok(Outcome::AwaitingQuiescence),
        RestartStopWindow::Custody(ms) => Duration::from_millis(ms),
        RestartStopWindow::Configured => open_timeout,
    };
    let reply = tokio::time::timeout(timeout, port.stop(&context.runtime, &request))
        .await
        .ok()
        .map(|result| {
            result.map_err(|error| {
                if matches!(error, AdapterError::StaleFence { .. }) {
                    None
                } else {
                    Some(error)
                }
            })
        });
    let reply = match restart_rollback_stop_result(reply) {
        RestartRollbackStop::Validate(receipt) => receipt,
        RestartRollbackStop::StaleFence => return Ok(Outcome::StaleFence),
        RestartRollbackStop::Pending(error) => {
            port.note_waiting(agent, lease, error);
            return Ok(Outcome::AwaitingQuiescence);
        }
    };
    let acknowledgement = port.prove(&request, reply)?;
    let current = port.confirm(tracked.as_deref(), lease)?;
    let result = port.finish(agent, &current, &acknowledgement).await?;
    Ok(result.resolve(Outcome::RolledBack))
}
