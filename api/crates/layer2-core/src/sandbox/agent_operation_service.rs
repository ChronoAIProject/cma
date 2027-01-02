use std::sync::Arc;

use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_bind_retry, turn_interrupt_gate, turn_issued_target, BindRetry, FirstSend, InterruptCheck,
    InterruptMode, InterruptStep, TurnClock,
};

use crate::{AgentId, Caller, RuntimeCapability};

use super::model_credit::{AgentTurnFunding, FundedAgentMessage};
use super::store::open_send_rules::SendState;
use super::store::{
    AgentConversationStore, AgentLogStore, AgentStore, SandboxLifecycleExecutionStore,
    SandboxMutationGuard, SandboxStore, SandboxStoreError,
};
use super::{
    Agent, AgentApprovalDecision, AgentOperationDelivery, AgentRuntimeRegistry,
    AgentSkillInstallStatus, AgentStatus, FirstMessageDelivery, SandboxStatus,
};

pub(super) const MAX_OPERATION_COMMIT_RETRIES: usize = 8;

#[path = "agent_linear_input.rs"]
mod linear_input;

#[path = "agent_operation_authority.rs"]
mod execution_authority;
#[path = "agent_operation_funding.rs"]
mod funding;

pub trait AgentOperationStore:
    AgentStore + AgentLogStore + AgentConversationStore + SandboxStore + SandboxLifecycleExecutionStore
{
}

impl<T> AgentOperationStore for T where
    T: AgentStore
        + AgentLogStore
        + AgentConversationStore
        + SandboxStore
        + SandboxLifecycleExecutionStore
{
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOperationReceipt {
    pub agent: Agent,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub delivery: AgentOperationDelivery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentMessageOutcome {
    Dispatched(AgentOperationReceipt),
    Queued { agent: Agent, sequence: u64 },
}

#[path = "agent_operation_error.rs"]
mod error;
pub use error::AgentOperationError;

#[derive(Clone)]
pub struct AgentOperationService {
    pub(super) model_credit_required: bool,
    pub(super) model_funding: Option<Arc<AgentTurnFunding>>,
    pub(super) funded_message: Option<FundedAgentMessage>,
    pub(super) skill_upgrades_enabled: bool,
    pub(super) instruction_policy: Arc<dyn super::AgentInstructionPolicy>,
    pub(super) settings_authority: Option<super::AgentSettingsAuthorization>,
    pub(super) command_claim: Option<super::agent_io::CommandClaim>,
    pub(super) execution_authority: Option<super::agent_io::CommandExecutionAuthorization>,
    pub(super) trigger_authority: Option<super::agent_io::TriggerExecutionAuthorization>,
    pub(super) connections: Arc<dyn super::SandboxCredentialPrerequisite>,
    pub(super) store: Arc<dyn AgentOperationStore>,
    pub(super) runtimes: Arc<dyn AgentRuntimeRegistry>,
}

impl AgentOperationService {
    pub fn new<S, R>(store: Arc<S>, runtimes: Arc<R>) -> Arc<Self>
    where
        S: AgentOperationStore + 'static,
        R: AgentRuntimeRegistry + 'static,
    {
        Arc::new(Self {
            model_credit_required: false,
            model_funding: None,
            funded_message: None,
            skill_upgrades_enabled: false,
            instruction_policy: Arc::new(super::agent_preferences::UnmanagedInstructions),
            settings_authority: None,
            command_claim: None,
            execution_authority: None,
            trigger_authority: None,
            store,
            runtimes,
            connections: Arc::new(super::FixedSandboxCredentialPrerequisite::Ready),
        })
    }

    pub fn with_connections(
        &self,
        connections: Arc<dyn super::SandboxCredentialPrerequisite>,
    ) -> Arc<Self> {
        Arc::new(Self {
            model_credit_required: self.model_credit_required,
            model_funding: self.model_funding.clone(),
            funded_message: self.funded_message.clone(),
            skill_upgrades_enabled: self.skill_upgrades_enabled,
            instruction_policy: self.instruction_policy.clone(),
            settings_authority: self.settings_authority.clone(),
            command_claim: self.command_claim.clone(),
            execution_authority: self.execution_authority.clone(),
            trigger_authority: self.trigger_authority.clone(),
            connections,
            store: self.store.clone(),
            runtimes: self.runtimes.clone(),
        })
    }

    pub fn with_model_credit_required(&self, required: bool) -> Arc<Self> {
        Arc::new(Self {
            model_credit_required: required,
            ..self.clone()
        })
    }

    pub(super) fn require_model_credit(&self) -> Result<(), AgentOperationError> {
        super::model_credit::require_available(
            self.model_credit_required && self.funded_message.is_none(),
        )
    }

    async fn agent_parent(
        &self,
        agent: &Agent,
        snapshot: Option<super::Sandbox>,
    ) -> Result<super::Sandbox, AgentOperationError> {
        match snapshot {
            Some(parent) => Some(parent),
            None => SandboxStore::get_sandbox(self.store.as_ref(), &agent.sandbox_id)
                .await
                .map_err(operation_store_error)?,
        }
        .filter(|parent| parent.id == agent.sandbox_id && parent.owner == agent.owner)
        .ok_or_else(|| {
            AgentOperationError::Corrupt("agent parent sandbox is absent or inconsistent".into())
        })
    }

    pub(super) async fn connected_parent(
        &self,
        agent: &Agent,
        snapshot: Option<super::Sandbox>,
    ) -> Result<super::Sandbox, AgentOperationError> {
        let sandbox = self.agent_parent(agent, snapshot).await?;
        self.connections.check_sandbox(&sandbox).await?;
        Ok(sandbox)
    }

    pub(super) async fn execute_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
        metadata: std::collections::BTreeMap<String, String>,
        task_acceptance: Option<&super::task_acceptance::TaskAcceptanceIntent>,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.require_owner_authority(caller)?;
        self.validate_message(&text)?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            require_granted(&current, [RuntimeCapability::Conversation])?;
            self.require_first_message_settled(&current)?;
            self.require_dispatch_available(&current)?;
            if !matches!(current.status, AgentStatus::Ready | AgentStatus::Paused) {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            }
            self.require_model_credit()?;
            let parent_snapshot = self.connected_parent(&current, parent_snapshot).await?;
            let (parent, queues) = self.check_parent_admission(&current, &parent_snapshot)?;
            if self.funded_message.is_some() && (queues || current.status == AgentStatus::Paused) {
                return Err(AgentOperationError::CheckpointInProgress);
            }
            // Existing queued records have no metadata field. Do not accept
            // metadata that a retained reader or lifecycle worker would lose.
            if (queues || current.status == AgentStatus::Paused)
                && (!metadata.is_empty() || task_acceptance.is_some())
            {
                return Err(AgentOperationError::InvalidRequest(
                    "queued message metadata is not supported".into(),
                ));
            }
            match current.status {
                AgentStatus::Ready if queues => {
                    match self.queue_message(current, text.clone(), parent).await {
                        Ok(outcome) => return Ok(outcome),
                        Err(AgentOperationError::Conflict) => continue,
                        Err(error) => return Err(error),
                    }
                }
                AgentStatus::Ready => match self
                    .fence_message(
                        current,
                        text.clone(),
                        parent,
                        metadata.clone(),
                        task_acceptance,
                    )
                    .await
                {
                    Ok(prepared) => {
                        return self
                            .dispatch_prepared(prepared)
                            .await
                            .map(AgentMessageOutcome::Dispatched);
                    }
                    Err(AgentOperationError::Conflict) => continue,
                    Err(error) => return Err(error),
                },
                AgentStatus::Paused => {
                    match self.queue_message(current, text.clone(), parent).await {
                        Ok(outcome) => return Ok(outcome),
                        Err(AgentOperationError::Conflict) => continue,
                        Err(error) => return Err(error),
                    }
                }
                status => return Err(AgentOperationError::StatusConflict { status }),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    pub(super) async fn parent_admission(
        &self,
        agent: &Agent,
        snapshot: Option<super::Sandbox>,
    ) -> Result<(SandboxMutationGuard, bool), AgentOperationError> {
        let sandbox = self.agent_parent(agent, snapshot).await?;
        self.check_parent_admission(agent, &sandbox)
    }

    pub(super) fn check_parent_admission(
        &self,
        agent: &Agent,
        sandbox: &super::Sandbox,
    ) -> Result<(SandboxMutationGuard, bool), AgentOperationError> {
        if sandbox.lifecycle.checkpoint_capture.is_some() {
            return Err(AgentOperationError::CheckpointInProgress);
        }
        // Claimed commands remain held until the parent publishes Active.
        if self.command_claim.is_some() && sandbox.status != SandboxStatus::Active {
            return Err(AgentOperationError::StatusConflict {
                status: agent.status,
            });
        }
        let queues = match sandbox.status {
            SandboxStatus::Paused => true,
            SandboxStatus::Active => false,
            SandboxStatus::Pausing | SandboxStatus::Reviving | SandboxStatus::Rotating => {
                if sandbox.in_flight_operation().is_none() {
                    return Err(AgentOperationError::Corrupt(
                        "sandbox status and admitted operation disagree".into(),
                    ));
                }
                true
            }
            _ => {
                return Err(AgentOperationError::StatusConflict {
                    status: agent.status,
                })
            }
        };
        Ok((SandboxMutationGuard::capture(sandbox), queues))
    }

    pub(super) async fn execute_steer(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.require_owner_authority(caller)?;
        self.validate_message(&text)?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            require_granted(
                &current,
                [RuntimeCapability::Conversation, RuntimeCapability::Steer],
            )?;
            self.require_active_status(&current, &[AgentStatus::Working])?;
            self.require_first_message_dispatch_settled(&current)?;
            self.require_dispatch_available(&current)?;
            let (parent, _) = self.parent_admission(&current, parent_snapshot).await?;
            match self.fence_steer(current, text.clone(), parent).await {
                Ok(prepared) => return self.dispatch_prepared(prepared).await,
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: blocked — Check an active turn before asking for send proof and fencing an Interrupt. | Authority, parent reads, guarded bind and runtime dispatch | turn_issued_target selects the original snapshot, turn_interrupt_gate checks the current status and dispatch, and turn_bind_retry gates a fresh read. | sandbox::agent_operation_tests::turn_control_cases::interrupt_requests_send_proof_before_refusing_a_reserved_first_message
    pub(super) async fn execute_interrupt(
        &self,
        caller: &Caller,
        id: &AgentId,
        admitted: Option<&super::agent_io::AdmittedAgentCommand>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.require_owner_authority(caller)?;
        let mut timing = super::agent_io::InterruptTiming::new(self.command_claim.as_ref());
        timing.queue_deadline = admitted.map(|command| command.queue_deadline.as_str());
        // The first bind validates the issuing snapshot in the transaction.
        // A conflict must fetch a new snapshot. The writer always reauthorizes.
        let mut issued = admitted.and_then(|command| {
            let (agent, parent) = self
                .execution_authority
                .as_ref()?
                .interrupt_readiness_target(&command.receipt.envelope)?;
            turn_issued_target(
                id.as_str(),
                agent.id.as_str(),
                agent.requested_stop_reason.is_some(),
                command.target_turn,
                agent.conversation.active_turn,
            )
            .then_some((agent, parent))
        });
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = match issued.take() {
                Some((agent, parent)) => (agent.clone(), Some(parent.clone())),
                None => self.owned_agent(caller, id).await?,
            };
            require_granted(
                &current,
                [
                    RuntimeCapability::Conversation,
                    RuntimeCapability::Interrupt,
                ],
            )?;
            let status = InterruptCheck::Status {
                mode: match current.status {
                    AgentStatus::Working => InterruptMode::Working,
                    AgentStatus::WaitingApproval => InterruptMode::WaitingApproval,
                    _ => InterruptMode::Other,
                },
                turn: current.conversation.active_turn,
            };
            match turn_interrupt_gate(status) {
                InterruptStep::RequestProof => self.request_send_proof(&current),
                InterruptStep::NoActiveTurn => return Err(AgentOperationError::NoActiveTurn),
                _ => return Err(AgentOperationError::StatusConflict { status: current.status }),
            }
            let first = current.conversation.first_message.as_ref();
            let delivery = first.map(|record| match record.state {
                FirstMessageDelivery::Queued => FirstSend::Queued,
                FirstMessageDelivery::DispatchFenced => FirstSend::DispatchFenced,
                FirstMessageDelivery::RecoveryRequired => FirstSend::RecoveryRequired,
                FirstMessageDelivery::WriteConfirmed => FirstSend::WriteConfirmed,
                FirstMessageDelivery::ExecutionObserved => FirstSend::ExecutionObserved,
                FirstMessageDelivery::Completed => FirstSend::Completed,
                FirstMessageDelivery::Failed => FirstSend::Failed,
            });
            if turn_interrupt_gate(InterruptCheck::First { delivery }) == InterruptStep::FirstReserved {
                let state = first.ok_or(AgentOperationError::Conflict)?.state;
                return Err(AgentOperationError::FirstMessageReserved { state });
            }
            let operation = InterruptCheck::Operation {
                installing: current.work.live_skills.iter()
                    .any(|skill| skill.status == AgentSkillInstallStatus::Pending),
                dispatch: current.conversation.operation.as_ref().map(|record| {
                    (super::agent_io::ledger_delivery(record.state), record.sequence)
                }),
            };
            match turn_interrupt_gate(operation) {
                InterruptStep::CheckParent => {}
                InterruptStep::InProgress(operation_sequence) => {
                    return Err(AgentOperationError::DispatchInProgress { operation_sequence });
                }
                InterruptStep::RecoveryRequired(operation_sequence) => {
                    return Err(AgentOperationError::DispatchRecoveryRequired { operation_sequence });
                }
                _ => return Err(AgentOperationError::StatusConflict { status: current.status }),
            }
            let (parent, _) = self.parent_admission(&current, parent_snapshot).await?;
            match self.fence_interrupt(current, parent, &mut timing).await {
                Ok(prepared) => return self.dispatch_timed(prepared, Some(&mut timing)).await,
                Err(error) => {
                    let conflict = matches!(error, AgentOperationError::Conflict);
                    let mut step = turn_bind_retry(conflict, admitted.is_some(), None);
                    if step == BindRetry::ReadClock {
                        let command = admitted.ok_or(AgentOperationError::Conflict)?;
                        let now = crate::now_rfc3339();
                        let clock = TurnClock {
                            now: crate::seconds_from_rfc3339(&now),
                            deadline: crate::seconds_from_rfc3339(&command.queue_deadline),
                        };
                        step = turn_bind_retry(conflict, true, Some(clock));
                    }
                    if step != BindRetry::Refresh {
                        return Err(error);
                    }
                }
            }
        }
        Err(AgentOperationError::Conflict)
    }

    /// A Stop cannot reach a turn whose send is unclear, and it is not claimed
    /// while that lasts. Ask for the runtime's own answer, which can end it.
    // formal: core — Pass on a hint for an unclear send. The durable records decide the check. | sandbox::store::open_send_rules::AgentOperationDelivery::send_state
    pub fn request_send_proof(&self, agent: &Agent) {
        let Some(send) = &agent.conversation.operation else {
            return;
        };
        if let SendState::Unclear = send.state.send_state() {
            self.runtimes.report_unclear_send(&agent.id);
        }
    }

    /// The ledger shows a send without a result. Ask for the runtime's answer.
    // formal: core — Pass on a hint for an unclear send. The durable records decide the check. | sandbox::store::open_send_rules::AgentOperationDelivery::send_state
    pub fn request_command_proof(&self, command: &super::agent_io::AdmittedAgentCommand) {
        let Some(observed) = &command.work.observation else {
            return;
        };
        if let SendState::Unclear = observed.delivery.send_state() {
            self.runtimes
                .report_unclear_send(&command.receipt.envelope.agent_id);
        }
    }

    pub(super) async fn execute_approval(
        &self,
        caller: &Caller,
        id: &AgentId,
        approval_id: String,
        decision: AgentApprovalDecision,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.require_owner_authority(caller)?;
        self.validate_approval_id(&approval_id)?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            require_granted(&current, [RuntimeCapability::Conversation])?;
            self.require_active_status(&current, &[AgentStatus::WaitingApproval])?;
            self.require_first_message_dispatch_settled(&current)?;
            self.require_dispatch_available(&current)?;
            let (parent, _) = self.parent_admission(&current, parent_snapshot).await?;
            match self
                .fence_approval(current, approval_id.clone(), decision, parent)
                .await
            {
                Ok(prepared) => return self.dispatch_prepared(prepared).await,
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    fn require_active_status(
        &self,
        agent: &Agent,
        statuses: &[AgentStatus],
    ) -> Result<u64, AgentOperationError> {
        if !statuses.contains(&agent.status) {
            return Err(AgentOperationError::StatusConflict {
                status: agent.status,
            });
        }
        agent
            .conversation
            .active_turn
            .filter(|turn| *turn > 0)
            .ok_or(AgentOperationError::NoActiveTurn)
    }

    pub(super) fn require_first_message_settled(
        &self,
        agent: &Agent,
    ) -> Result<(), AgentOperationError> {
        if let Some(record) = agent
            .conversation
            .first_message
            .as_ref()
            .filter(|record| !record.is_terminal())
        {
            return Err(AgentOperationError::FirstMessageReserved {
                state: record.state,
            });
        }
        Ok(())
    }

    pub(super) fn require_first_message_dispatch_settled(
        &self,
        agent: &Agent,
    ) -> Result<(), AgentOperationError> {
        if let Some(record) = agent.conversation.first_message.as_ref().filter(|record| {
            matches!(
                record.state,
                FirstMessageDelivery::Queued
                    | FirstMessageDelivery::DispatchFenced
                    | FirstMessageDelivery::RecoveryRequired
            )
        }) {
            return Err(AgentOperationError::FirstMessageReserved {
                state: record.state,
            });
        }
        Ok(())
    }

    pub(super) fn require_dispatch_available(
        &self,
        agent: &Agent,
    ) -> Result<(), AgentOperationError> {
        if agent
            .work
            .live_skills
            .iter()
            .any(|skill| skill.status == AgentSkillInstallStatus::Pending)
        {
            return Err(AgentOperationError::StatusConflict {
                status: agent.status,
            });
        }
        match agent.conversation.operation.as_ref() {
            Some(record) if record.state == AgentOperationDelivery::DispatchFenced => {
                Err(AgentOperationError::DispatchInProgress {
                    operation_sequence: record.sequence,
                })
            }
            Some(record) if record.state == AgentOperationDelivery::RecoveryRequired => {
                Err(AgentOperationError::DispatchRecoveryRequired {
                    operation_sequence: record.sequence,
                })
            }
            _ => Ok(()),
        }
    }
}

fn require_granted(
    agent: &Agent,
    required: impl IntoIterator<Item = RuntimeCapability>,
) -> Result<(), AgentOperationError> {
    agent
        .capabilities
        .require(required)
        .map_err(|capability| AgentOperationError::CapabilityUnsupported { capability })
}

pub(super) fn operation_store_error(error: SandboxStoreError) -> AgentOperationError {
    match error {
        SandboxStoreError::NotFound => AgentOperationError::NotFound,
        SandboxStoreError::Budget(reason) => AgentOperationError::Budget(reason),
        SandboxStoreError::AdmissionPaused => AgentOperationError::AdmissionPaused,
        SandboxStoreError::CreditRestricted => AgentOperationError::CreditRestricted,
        SandboxStoreError::SessionCapacityUnavailable => {
            AgentOperationError::SessionCapacityUnavailable
        }
        SandboxStoreError::Conflict => AgentOperationError::Conflict,
        SandboxStoreError::AuthorityEnded => AgentOperationError::Forbidden,
        SandboxStoreError::CheckpointInProgress => AgentOperationError::CheckpointInProgress,
        SandboxStoreError::SequenceConflict => {
            AgentOperationError::Corrupt("agent log sequence is inconsistent".into())
        }
        SandboxStoreError::AgentLogCapacityExceeded => AgentOperationError::LogCapacityExceeded,
        SandboxStoreError::Corrupt(detail) => AgentOperationError::Corrupt(detail),
        other => AgentOperationError::Unavailable(other.to_string()),
    }
}
