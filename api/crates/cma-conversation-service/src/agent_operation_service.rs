use std::sync::Arc;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandClaim, CommandExecutionAuthorization, InterruptTiming,
    TriggerExecutionAuthorization,
};
use layer2_core::sandbox::model_credit::{AgentTurnFunding, FundedAgentMessage};
use layer2_core::sandbox::task_acceptance::TaskAcceptanceIntent;

use crate::execution_policy::interrupt_queue_expired;
use crate::operation_admission::rules::{
    active_turn, approval_id_operation_result, capability_operation_result, first_message_reservation,
    message_dispatch,
    message_status, operation_agent_read, operation_available, ActiveTurn, DispatchGate,
    FirstMessageBoundary, MessageDispatch,
};
use crate::operation_authority::rules::issued_interrupt_scope;
use crate::operation_commit::rules::{operation_write_retry, OperationWrite};
use crate::operation_funding::rules::funded_input_available;
use crate::operation_parent::rules::{operation_parent, operation_parent_identity, ParentPlan};

use layer2_core::{now_rfc3339, seconds_from_rfc3339, AgentId, Caller, RuntimeCapability};

use layer2_core::sandbox::store::{
    AgentConversationStore, AgentLogStore, AgentStore, SandboxLifecycleExecutionStore,
    SandboxMutationGuard, SandboxStore,
};
use layer2_core::sandbox::{
    Agent, AgentApprovalDecision, AgentInstructionPolicy, AgentOperationDelivery,
    AgentRuntimeRegistry, AgentSettingsAuthorization, AgentStatus, FixedSandboxCredentialPrerequisite,
    Sandbox, SandboxCredentialPrerequisite, UnmanagedInstructions,
};

pub(super) const MAX_OPERATION_COMMIT_RETRIES: usize = 8;

#[path = "agent_linear_input.rs"]
mod linear_input;

#[path = "agent_operation_authority.rs"]
mod execution_authority;
#[path = "agent_operation_funding.rs"]
mod funding;
#[path = "agent_skill_service.rs"]
mod live_skills;

pub trait AgentOperationStore:
    SettingsInputStore + AgentLogStore + AgentConversationStore + SandboxLifecycleExecutionStore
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

use layer2_core::sandbox::{AgentOperationError, SettingsInputStore};
pub(super) use layer2_core::sandbox::operation_store_error;

#[derive(Clone)]
pub struct AgentOperationService {
    pub(super) model_credit_required: bool,
    pub(super) model_funding: Option<Arc<AgentTurnFunding>>,
    pub(super) funded_message: Option<FundedAgentMessage>,
    pub(super) skill_upgrades_enabled: bool,
    pub(super) instruction_policy: Arc<dyn AgentInstructionPolicy>,
    pub(super) settings_authority: Option<AgentSettingsAuthorization>,
    pub(super) command_claim: Option<CommandClaim>,
    pub(super) execution_authority: Option<CommandExecutionAuthorization>,
    pub(super) trigger_authority: Option<TriggerExecutionAuthorization>,
    pub(super) connections: Arc<dyn SandboxCredentialPrerequisite>,
    pub(super) store: Arc<dyn AgentOperationStore>,
    pub(super) runtimes: Arc<dyn AgentRuntimeRegistry>,
}

impl AgentOperationService {
    // formal: no decision — Initialize the operation service with fixed defaults and the supplied Store and runtime registry.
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
            instruction_policy: Arc::new(UnmanagedInstructions),
            settings_authority: None,
            command_claim: None,
            execution_authority: None,
            trigger_authority: None,
            store,
            runtimes,
            connections: Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        })
    }

    // formal: core — Retain the exact Agent returned by the store or report that the record is absent. | operation_admission::rules::operation_agent_read
    pub(crate) async fn read_operation_agent(&self, id: &AgentId) -> Result<Agent, AgentOperationError> {
        let observed = AgentStore::get_agent(self.store.as_ref(), id)
            .await
            .map_err(operation_store_error)?;
        operation_agent_read(observed).map_err(|()| AgentOperationError::NotFound)
    }

    // formal: no decision — Replace the connection prerequisite with the supplied instance and copy the other fields.
    pub fn with_connections(
        &self,
        connections: Arc<dyn SandboxCredentialPrerequisite>,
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

    // formal: no decision — Store the supplied model-credit flag and clone the other fields.
    pub fn with_model_credit_required(&self, required: bool) -> Arc<Self> {
        Arc::new(Self {
            model_credit_required: required,
            ..self.clone()
        })
    }

    // formal: core — Refuse a required operation only when its funded message is absent. | operation_funding::rules::funded_input_available
    pub(super) fn require_model_credit(&self) -> Result<(), AgentOperationError> {
        if funded_input_available(self.model_credit_required, self.funded_message.as_ref()) {
            Ok(())
        } else {
            Err(AgentOperationError::ModelFundingUnsupported)
        }
    }

    // formal: core — Keep the supplied or looked-up parent only when its owner and Sandbox match the Agent. | operation_parent::rules::operation_parent_identity
    async fn agent_parent(
        &self,
        agent: &Agent,
        snapshot: Option<Sandbox>,
    ) -> Result<Sandbox, AgentOperationError> {
        let parent = match snapshot {
            Some(parent) => Some(parent),
            None => SandboxStore::get_sandbox(self.store.as_ref(), &agent.sandbox_id)
                .await
                .map_err(operation_store_error)?,
        };
        let identity = parent
            .as_ref()
            .map(|parent| (parent.id.as_str(), parent.owner.as_str()));
        let matching = operation_parent_identity(agent.sandbox_id.as_str(), agent.owner.as_str(), identity);
        match parent {
            Some(parent) if matching => Ok(parent),
            _ => Err(AgentOperationError::Corrupt(
                "agent parent sandbox is absent or inconsistent".into(),
            )),
        }
    }

    // formal: core — Check the matching parent before the existing credential prerequisite. | operation_parent::rules::operation_parent_identity
    pub(super) async fn connected_parent(
        &self,
        agent: &Agent,
        snapshot: Option<Sandbox>,
    ) -> Result<Sandbox, AgentOperationError> {
        let sandbox = self.agent_parent(agent, snapshot).await?;
        self.connections.check_sandbox(&sandbox).await?;
        Ok(sandbox)
    }

    // formal: core — Admit the original status and route the message with queue refusal precedence. | operation_admission::rules::message_dispatch
    pub(super) async fn execute_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
        metadata: std::collections::BTreeMap<String, String>,
        task_acceptance: Option<&TaskAcceptanceIntent>,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        self.require_owner_authority(caller)?;
        self.validate_message(&text)?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            require_granted(&current, [RuntimeCapability::Conversation])?;
            self.require_first_message_settled(&current)?;
            self.require_dispatch_available(&current)?;
            let Some(status) = message_status(current.status) else {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            };
            self.require_model_credit()?;
            let parent_snapshot = self.connected_parent(&current, parent_snapshot).await?;
            let (parent, queues) = self.check_parent_admission(&current, &parent_snapshot)?;
            match message_dispatch(
                status,
                queues,
                self.funded_message.is_some(),
                metadata.len(),
                task_acceptance.is_some(),
            ) {
                MessageDispatch::FundingCheckpoint => {
                    return Err(AgentOperationError::CheckpointInProgress);
                }
                MessageDispatch::QueueMetadata => {
                    return Err(AgentOperationError::InvalidRequest(
                        "queued message metadata is not supported".into(),
                    ));
                }
                MessageDispatch::Queue => {
                    match self.queue_message(current, text.clone(), parent).await {
                        Ok(outcome) => return Ok(outcome),
                        Err(AgentOperationError::Conflict) => continue,
                        Err(error) => return Err(error),
                    }
                }
                MessageDispatch::Direct => match self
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
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: core — Use the exact parent for the shared admission decision and Store guard. | operation_parent::rules::operation_parent
    pub(super) async fn parent_admission(
        &self,
        agent: &Agent,
        snapshot: Option<Sandbox>,
    ) -> Result<(SandboxMutationGuard, bool), AgentOperationError> {
        let sandbox = self.agent_parent(agent, snapshot).await?;
        self.check_parent_admission(agent, &sandbox)
    }

    // formal: core — Keep checkpoint, claimed command and in-flight parent precedence at the durable guard. | operation_parent::rules::operation_parent
    pub(super) fn check_parent_admission(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
    ) -> Result<(SandboxMutationGuard, bool), AgentOperationError> {
        let queues = match operation_parent(
            sandbox.status,
            sandbox.lifecycle.checkpoint_capture.as_ref(),
            self.command_claim.as_ref(),
            sandbox.in_flight_operation(),
        ) {
            ParentPlan::Checkpoint => return Err(AgentOperationError::CheckpointInProgress),
            ParentPlan::Conflict => {
                return Err(AgentOperationError::StatusConflict {
                    status: agent.status,
                })
            }
            ParentPlan::Corrupt => {
                return Err(AgentOperationError::Corrupt(
                    "sandbox status and admitted operation disagree".into(),
                ))
            }
            ParentPlan::Enter => false,
            ParentPlan::Queue => true,
        };
        Ok((SandboxMutationGuard::capture(sandbox), queues))
    }

    // formal: core — Dispatch the original prepared steer and retry only a write conflict. | operation_commit::rules::operation_write_retry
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
            let observed = match self.fence_steer(current, text.clone(), parent).await {
                Ok(prepared) => Ok(prepared),
                Err(AgentOperationError::Conflict) => Err(None),
                Err(error) => Err(Some(error)),
            };
            match operation_write_retry(observed) {
                OperationWrite::Dispatch(prepared) => return self.dispatch_prepared(prepared).await,
                OperationWrite::Retry => continue,
                OperationWrite::Refuse(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: core — Reuse an issuing snapshot only under the checked Agent and turn, then retain the existing transaction and writer fences. | operation_authority::rules::issued_interrupt_scope
    pub(super) async fn execute_interrupt(
        &self,
        caller: &Caller,
        id: &AgentId,
        admitted: Option<&AdmittedAgentCommand>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.require_owner_authority(caller)?;
        let mut timing = InterruptTiming::new(self.command_claim.as_ref());
        timing.set_queue_deadline(admitted.map(|command| command.queue_deadline.as_str()));
        // The first bind validates the issuing snapshot in the transaction.
        // A conflict must fetch a new snapshot. The writer always reauthorizes.
        let snapshot = admitted.and_then(|command| {
            let (agent, parent) = self
                .execution_authority
                .as_ref()?
                .interrupt_readiness_target(&command.receipt.envelope)?;
            Some((agent, parent, command.target_turn))
        });
        let mut issued = match snapshot {
            Some((agent, parent, turn))
                if issued_interrupt_scope(
                    id.as_str(),
                    agent.id.as_str(),
                    agent.requested_stop_reason.is_some(),
                    turn,
                    agent.conversation.active_turn,
                ) =>
            {
                Some((agent, parent))
            }
            _ => None,
        };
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
            self.require_active_status(
                &current,
                &[AgentStatus::Working, AgentStatus::WaitingApproval],
            )?;
            self.require_first_message_dispatch_settled(&current)?;
            self.require_dispatch_available(&current)?;
            let (parent, _) = self.parent_admission(&current, parent_snapshot).await?;
            match self.fence_interrupt(current, parent, &mut timing).await {
                Ok(prepared) => return self.dispatch_timed(prepared, Some(&mut timing)).await,
                Err(error @ AgentOperationError::Conflict) => {
                    if let Some(command) = admitted {
                        let now = now_rfc3339();
                        if interrupt_queue_expired(
                            true,
                            seconds_from_rfc3339(&command.queue_deadline),
                            seconds_from_rfc3339(&now),
                        ) {
                            return Err(error);
                        }
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: core — Dispatch the original prepared approval and retry only a write conflict. | operation_commit::rules::operation_write_retry
    pub(super) async fn execute_approval(
        &self,
        caller: &Caller,
        id: &AgentId,
        approval_id: String,
        decision: AgentApprovalDecision,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.require_owner_authority(caller)?;
        approval_id_operation_result(&approval_id)?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            require_granted(&current, [RuntimeCapability::Conversation])?;
            self.require_active_status(&current, &[AgentStatus::WaitingApproval])?;
            self.require_first_message_dispatch_settled(&current)?;
            self.require_dispatch_available(&current)?;
            let (parent, _) = self.parent_admission(&current, parent_snapshot).await?;
            let observed = match self
                .fence_approval(current, approval_id.clone(), decision, parent)
                .await
            {
                Ok(prepared) => Ok(prepared),
                Err(AgentOperationError::Conflict) => Err(None),
                Err(error) => Err(Some(error)),
            };
            match operation_write_retry(observed) {
                OperationWrite::Dispatch(prepared) => return self.dispatch_prepared(prepared).await,
                OperationWrite::Retry => continue,
                OperationWrite::Refuse(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    // formal: core — Refuse an invalid status before an absent or zero active turn. | operation_admission::rules::active_turn
    fn require_active_status(
        &self,
        agent: &Agent,
        statuses: &[AgentStatus],
    ) -> Result<u64, AgentOperationError> {
        match active_turn(agent.status, statuses, agent.conversation.active_turn) {
            ActiveTurn::RefuseStatus => Err(AgentOperationError::StatusConflict { status: agent.status }),
            ActiveTurn::NoTurn => Err(AgentOperationError::NoActiveTurn),
            ActiveTurn::Current(sequence) => Ok(sequence),
        }
    }

    // formal: core — A nonterminal first message blocks admission with its original delivery state. | operation_admission::rules::first_message_reservation
    pub(super) fn require_first_message_settled(
        &self,
        agent: &Agent,
    ) -> Result<(), AgentOperationError> {
        let delivery = agent.conversation.first_message.as_ref().map(|record| record.state);
        match first_message_reservation(FirstMessageBoundary::Terminal, delivery) {
            Some(state) => Err(AgentOperationError::FirstMessageReserved { state }),
            None => Ok(()),
        }
    }

    // formal: core — Only an unsettled dispatch blocks active-turn controls, with its original delivery state. | operation_admission::rules::first_message_reservation
    pub(super) fn require_first_message_dispatch_settled(
        &self,
        agent: &Agent,
    ) -> Result<(), AgentOperationError> {
        let delivery = agent.conversation.first_message.as_ref().map(|record| record.state);
        match first_message_reservation(FirstMessageBoundary::Dispatch, delivery) {
            Some(state) => Err(AgentOperationError::FirstMessageReserved { state }),
            None => Ok(()),
        }
    }

    // formal: core — Check every original live skill and preserve the exact provisional operation refusal. | operation_admission::rules::operation_available
    pub(super) fn require_dispatch_available(&self, agent: &Agent) -> Result<(), AgentOperationError> {
        let skills: Vec<_> = agent.work.live_skills.iter().map(|skill| skill.status).collect();
        let operation = agent.conversation.operation.as_ref().map(|record| (record.sequence, record.state));
        match operation_available(&skills, operation) {
            DispatchGate::SkillPending => Err(AgentOperationError::StatusConflict { status: agent.status }),
            DispatchGate::InProgress(operation_sequence) => Err(AgentOperationError::DispatchInProgress { operation_sequence }),
            DispatchGate::RecoveryRequired(operation_sequence) => Err(AgentOperationError::DispatchRecoveryRequired { operation_sequence }),
            DispatchGate::Available => Ok(()),
        }
    }

}

// formal: core — Preserve the first capability refusal from the canonical grant check. | operation_admission::rules::capability_operation_result
fn require_granted(
    agent: &Agent,
    required: impl IntoIterator<Item = RuntimeCapability>,
) -> Result<(), AgentOperationError> {
    capability_operation_result(agent.capabilities.require(required))
}
