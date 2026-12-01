use std::{collections::HashSet, sync::Arc};

use layer2_core::sandbox::store::{
    AgentControlStore, AgentControlStoreError, AgentControlTarget, AgentStopRequest, PageRequest,
    SandboxLifecycleExecutionStore, SandboxStoreError, MAX_PAGE_SIZE, MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use layer2_core::sandbox::{Agent, AgentStopReason, AgentWorkStep, Sandbox};
use layer3_adapter::wire::v4::{
    MutationProvenance, RestartAgentRequest, RestartAgentResponse, StopAgentRequest,
    StopAgentResponse,
};
use layer3_adapter::{AdapterError, RuntimeHandle};
use serde::{Deserialize, Serialize};

use super::live_agents::LiveAgentRegistry;
use super::worker::{LiveAgentStopper, SandboxDependencyError};

/// Persist the exact supervisor acknowledgement with the admitted receiver lineage.
/// The store checks the current lifecycle fence before reading or publishing it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
#[allow(
    dead_code,
    reason = "C5 and F17 consume the published receipt during cutover"
)]
pub(crate) enum DurableAgentControlReceipt {
    Stop {
        provenance: MutationProvenance,
        response: StopAgentResponse,
    },
    Restart {
        provenance: MutationProvenance,
        response: RestartAgentResponse,
    },
}

#[allow(
    dead_code,
    reason = "C5 and F17 consume the published receipt during cutover"
)]
impl DurableAgentControlReceipt {
    pub(crate) fn stop(
        request: &StopAgentRequest,
        response: StopAgentResponse,
    ) -> Result<Self, AdapterError> {
        let provenance = validated_provenance(
            request,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        if request.request.slot.0.is_empty()
            || response.receipt.slot != request.request.slot
            || response.receipt.live_processes != 0
        {
            return Err(AdapterError::Rejected(
                "Stop receipt did not prove the admitted slot is empty".into(),
            ));
        }
        Ok(Self::Stop {
            provenance,
            response,
        })
    }

    pub(crate) fn restart(
        request: &RestartAgentRequest,
        response: RestartAgentResponse,
    ) -> Result<Self, AdapterError> {
        let provenance = validated_provenance(
            request,
            &request.request.rt_op_id,
            response.authority_fence,
            &response.receipt.rt_op_id,
        )?;
        let target = &request.request.agent;
        if target.agent_id.0.is_empty()
            || target.conversation_id.0.is_empty()
            || response.receipt.reopened.agent_id != target.agent_id
            || response.receipt.reopened.conversation_id != target.conversation_id
        {
            return Err(AdapterError::Rejected(
                "Restart receipt did not reopen the admitted conversation".into(),
            ));
        }
        Ok(Self::Restart {
            provenance,
            response,
        })
    }
}

fn validated_provenance<T>(
    request: &layer3_adapter::wire::FencedRequest<T>,
    requested_op: &str,
    response_fence: u64,
    received_op: &str,
) -> Result<MutationProvenance, AdapterError> {
    let provenance = request.provenance.as_ref().filter(|provenance| {
        provenance.originating_fence != 0
            && provenance.originating_fence <= response_fence
            && provenance.runtime.generation != 0
            && !provenance.runtime.sandbox_id.is_empty()
            && !provenance.runtime.home_identity.is_empty()
            && !provenance.runtime.boot_id.is_empty()
            && provenance
                .workspace_id
                .as_ref()
                .is_some_and(|id| !id.is_empty())
    });
    if requested_op.is_empty()
        || requested_op != received_op
        || response_fence != request.authority_fence
    {
        return Err(AdapterError::Rejected(
            "Agent control receipt did not match the admitted operation and fence".into(),
        ));
    }
    provenance.cloned().ok_or_else(|| {
        AdapterError::Rejected("Agent control receipt requires exact receiver provenance".into())
    })
}

const AGENT_STORE_UNAVAILABLE: &str = "sandbox agent control is temporarily unavailable";
const AGENT_STATE_CHANGED: &str = "sandbox agent state changed during retirement";
const AGENT_STATE_INVALID: &str = "sandbox agent state is not usable";
const AGENT_BOUNDARY_INVALID: &str = "sandbox agent lineage is outside retirement authority";

/// Durable retirement gate between SandboxWorker and AgentWorker.
pub(crate) struct DurableLiveAgentStopper {
    lifecycle: Arc<dyn SandboxLifecycleExecutionStore>,
    controls: Arc<dyn AgentControlStore>,
    registry: Arc<LiveAgentRegistry>,
}

impl DurableLiveAgentStopper {
    pub(crate) fn new<S>(store: Arc<S>, registry: Arc<LiveAgentRegistry>) -> Self
    where
        S: SandboxLifecycleExecutionStore + AgentControlStore + 'static,
    {
        Self {
            lifecycle: store.clone(),
            controls: store,
            registry,
        }
    }

    async fn ensure_stopping(
        &self,
        sandbox: &Sandbox,
        agent: Agent,
    ) -> Result<Agent, SandboxDependencyError> {
        if agent.requested_stop_reason.is_some() {
            validate_stop_work(sandbox, &agent)?;
        }
        if agent
            .requested_stop_reason
            .as_ref()
            .is_some_and(|reason| reason != &AgentStopReason::SandboxRetired)
        {
            return Ok(agent);
        }

        let observed = agent.clone();
        let result = self
            .controls
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&agent),
                reason: AgentStopReason::SandboxRetired,
                requested_at: sandbox.updated_at.clone(),
            })
            .await
            .map_err(|error| control_store_failure(sandbox, &agent, error))?
            .into_agent();
        validate_control_result(sandbox, &observed, &result)?;
        Ok(result)
    }
}

#[async_trait::async_trait]
impl LiveAgentStopper for DurableLiveAgentStopper {
    async fn stop_live_agents(
        &self,
        sandbox: &Sandbox,
        _runtime: Option<&RuntimeHandle>,
        _operation_id: &str,
    ) -> Result<(), SandboxDependencyError> {
        let agents = retirement_agents(self.lifecycle.as_ref(), sandbox).await?;
        let mut has_live_agents = false;
        for agent in agents {
            if !agent.status.is_live() {
                continue;
            }
            let stopping = self.ensure_stopping(sandbox, agent).await?;
            has_live_agents |= stopping.status.is_live();
            self.registry.fence(
                &stopping.id,
                stopping.conversation.runtime_generation,
                stopping.work.next_fence,
            );
        }

        if has_live_agents {
            Err(SandboxDependencyError::AgentsStopping)
        } else {
            Ok(())
        }
    }
}

fn validate_agent(sandbox: &Sandbox, agent: &Agent) -> Result<(), SandboxDependencyError> {
    if agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner {
        tracing::error!(
            sandbox_id = %sandbox.id,
            agent_id = %agent.id,
            sandbox_matches = agent.sandbox_id == sandbox.id,
            owner_matches = agent.owner == sandbox.owner,
            "sandbox retirement read an agent outside its authority"
        );
        return Err(SandboxDependencyError::Security(
            AGENT_BOUNDARY_INVALID.into(),
        ));
    }
    if agent.revision == 0
        || agent.work.next_fence == 0
        || agent.conversation.runtime_generation == Some(0)
    {
        return Err(invalid_agent_state(
            sandbox,
            "sandbox agent has invalid durable authority",
        ));
    }
    Ok(())
}

fn validate_stop_work(sandbox: &Sandbox, agent: &Agent) -> Result<(), SandboxDependencyError> {
    if matches!(
        agent.work.step,
        AgentWorkStep::FenceInteraction
            | AgentWorkStep::CloseProcess
            | AgentWorkStep::PublishStopped
            | AgentWorkStep::RestartTeardown
    ) {
        Ok(())
    } else {
        Err(invalid_agent_state(
            sandbox,
            "requested agent stop has no active stop work",
        ))
    }
}

fn validate_control_result(
    sandbox: &Sandbox,
    observed: &Agent,
    result: &Agent,
) -> Result<(), SandboxDependencyError> {
    validate_agent(sandbox, result)?;
    if result.id != observed.id
        || result.worktree_id != observed.worktree_id
        || result.workspace_id != observed.workspace_id
    {
        tracing::error!(
            sandbox_id = %sandbox.id,
            agent_id = %observed.id,
            "agent stop scheduling crossed its durable control target"
        );
        return Err(SandboxDependencyError::Security(
            AGENT_BOUNDARY_INVALID.into(),
        ));
    }
    if observed.status == layer2_core::sandbox::AgentStatus::Starting
        && observed.work.step == AgentWorkStep::RestartConversation
        && result.status == layer2_core::sandbox::AgentStatus::Stopped
        && result.stop_reason == Some(AgentStopReason::Owner)
        && result.stopped_at.is_some()
        && result.work.step == AgentWorkStep::None
        && result.work.lease.is_none()
        && result.work.cleanup_debt.is_empty()
        && result.work.next_fence == observed.work.next_fence
        && observed.revision.checked_add(1) == Some(result.revision)
    {
        return Ok(());
    }
    if !result.status.is_live()
        || result.requested_stop_reason != Some(AgentStopReason::SandboxRetired)
    {
        return Err(invalid_agent_state(
            sandbox,
            "agent stop scheduling returned an invalid state",
        ));
    }
    validate_stop_work(sandbox, result)
}

fn sandbox_store_failure(sandbox: &Sandbox, error: SandboxStoreError) -> SandboxDependencyError {
    tracing::error!(sandbox_id = %sandbox.id, error = %error, "could not read retiring sandbox agents");
    match error {
        SandboxStoreError::Unavailable(_) => {
            SandboxDependencyError::Transient(AGENT_STORE_UNAVAILABLE.into())
        }
        SandboxStoreError::NotFound
        | SandboxStoreError::Conflict
        | SandboxStoreError::SequenceConflict => {
            SandboxDependencyError::Transient(AGENT_STATE_CHANGED.into())
        }
        _ => SandboxDependencyError::Validation(AGENT_STATE_INVALID.into()),
    }
}

fn control_store_failure(
    sandbox: &Sandbox,
    agent: &Agent,
    error: AgentControlStoreError,
) -> SandboxDependencyError {
    tracing::error!(
        sandbox_id = %sandbox.id,
        agent_id = %agent.id,
        error = %error,
        "could not schedule retiring sandbox agent stop"
    );
    match error {
        AgentControlStoreError::Unavailable(_) => {
            SandboxDependencyError::Transient(AGENT_STORE_UNAVAILABLE.into())
        }
        AgentControlStoreError::NotFound
        | AgentControlStoreError::StatusConflict { .. }
        | AgentControlStoreError::RestartEvidenceRequired
        | AgentControlStoreError::RestartTurnUnsettled
        | AgentControlStoreError::StopReasonConflict
        | AgentControlStoreError::WorktreeRecoveryConflict
        | AgentControlStoreError::LimitReached { .. }
        | AgentControlStoreError::Conflict => {
            SandboxDependencyError::Transient(AGENT_STATE_CHANGED.into())
        }
        AgentControlStoreError::WorkConflict { .. } | AgentControlStoreError::Corrupt(_) => {
            SandboxDependencyError::Validation(AGENT_STATE_INVALID.into())
        }
    }
}

fn invalid_agent_state(sandbox: &Sandbox, internal: &'static str) -> SandboxDependencyError {
    tracing::error!(sandbox_id = %sandbox.id, detail = internal, "retiring sandbox agent state is invalid");
    SandboxDependencyError::Validation(AGENT_STATE_INVALID.into())
}

#[cfg(test)]
#[path = "live_agent_stopper_tests.rs"]
mod tests;

pub(super) async fn retirement_agents(
    lifecycle: &dyn SandboxLifecycleExecutionStore,
    sandbox: &Sandbox,
) -> Result<Vec<Agent>, SandboxDependencyError> {
    let mut agents = Vec::new();
    let mut agent_ids = HashSet::new();
    let mut seen_cursors = HashSet::new();
    let mut cursor = None;

    loop {
        let page = lifecycle
            .sandbox_agents(
                &sandbox.id,
                &PageRequest::new(MAX_PAGE_SIZE, cursor.clone()).expect("valid page size"),
            )
            .await
            .map_err(|error| sandbox_store_failure(sandbox, error))?;
        if page.items.len() > usize::from(MAX_PAGE_SIZE) {
            return Err(invalid_agent_state(
                sandbox,
                "sandbox-agent page exceeded its requested bound",
            ));
        }
        if page.next.is_some() && page.items.is_empty() {
            return Err(invalid_agent_state(
                sandbox,
                "sandbox-agent cursor advanced without an item",
            ));
        }
        for agent in page.items {
            validate_agent(sandbox, &agent)?;
            if !agent_ids.insert(agent.id.clone()) {
                return Err(invalid_agent_state(
                    sandbox,
                    "sandbox-agent pagination repeated an agent",
                ));
            }
            agents.push(agent);
            if agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS {
                return Err(invalid_agent_state(
                    sandbox,
                    "sandbox-agent set exceeded its lifecycle bound",
                ));
            }
        }

        let Some(next) = page.next else {
            return Ok(agents);
        };
        if cursor.as_ref() == Some(&next) || !seen_cursors.insert(next.clone()) {
            return Err(invalid_agent_state(
                sandbox,
                "sandbox-agent cursor did not make progress",
            ));
        }
        cursor = Some(next);
    }
}
