//! Keep the numbered Stop and Delete retry on the current admitted claim.
use std::{
    future::Future,
    time::{Duration, SystemTime},
};

use cma_operation_runner::fenced_timeout::{
    control_retry_custody::control_retry_custody,
    delete_agent_rules::{control_retry_delay, control_retry_write_delay},
    Confirmed, Outcome,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
    AgentId,
};
use layer3_adapter::AdapterError;

use super::{
    cleanup_retry::same_cleanup_claim,
    control_retry_rules::{control_retry_admission, ControlRetryAdmission},
    support::{cleanup_failure, retry_delay::retry_decision},
};

pub struct ControlRetryConfig {
    pub delay: Duration,
    pub policy_enabled: bool,
}

pub trait ControlRetryPort: Sync {
    fn read_agent(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<Option<Agent>, SandboxStoreError>> + Send;

    fn read_tail(
        &self,
        id: &AgentId,
        sequence: u64,
    ) -> impl Future<Output = Result<Option<AgentLogEntry>, SandboxStoreError>> + Send;

    fn write_retry(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        tail: Option<&AgentLogEntry>,
        failure_class: &str,
        delay: Duration,
    ) -> impl Future<Output = Result<Confirmed<()>, SandboxStoreError>> + Send;
}

// formal: blocked — Read the original Agent, check current numbered custody and then publish the retry with its exact tail. | Store futures, wall clock and Adapter error | control_retry_custody, control_retry_admission, control_retry_delay, control_retry_write_delay | scoped_agent_control::control_retry_preserves_custody_and_tail_order
pub async fn run_control_retry(
    port: &impl ControlRetryPort,
    claimed: &Agent,
    admitted: &ActiveOpLease,
    error: AdapterError,
    config: ControlRetryConfig,
    clock: impl FnOnce() -> SystemTime,
) -> Result<Outcome, SandboxStoreError> {
    let Some(current) = port.read_agent(&claimed.id).await? else {
        return Ok(Outcome::Superseded);
    };
    let custody = control_retry_custody(
        current.operation_fence(),
        current.operation_lease(),
        admitted,
    );
    let first = control_retry_admission(&custody, None);
    let next = if matches!(first, ControlRetryAdmission::CheckClaim) {
        let same = same_cleanup_claim(claimed, &current, &admitted.owner_member, clock());
        control_retry_admission(&custody, Some(same))
    } else {
        first
    };
    let lease = match next {
        ControlRetryAdmission::Publish(lease) => lease,
        ControlRetryAdmission::StaleFence => return Ok(Outcome::StaleFence),
        ControlRetryAdmission::Superseded | ControlRetryAdmission::CheckClaim => {
            return Ok(Outcome::Superseded);
        }
    };
    let failure = cleanup_failure(error);
    let base = control_retry_delay(
        failure.is_runtime_hold(),
        lease.op_kind == MajorOpKind::StopAgent,
        config.delay.as_nanos(),
    )
    .map_or(config.delay, Duration::from_secs);
    let decision = retry_decision(&current, &failure, base, config.policy_enabled);
    let delay = control_retry_write_delay(base, decision.delay, decision.parked);
    let tail = port
        .read_tail(&current.id, current.conversation.last_seq)
        .await?;
    let confirmed = port
        .write_retry(&current, lease, tail.as_ref(), failure.class(), delay)
        .await?;
    Ok(confirmed.resolve(Outcome::RetryScheduled))
}
