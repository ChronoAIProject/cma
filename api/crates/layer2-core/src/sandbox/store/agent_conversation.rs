use async_trait::async_trait;
use cma_conversation_domain::mutation_admission::{
    admit_under_parent, admits_new_input, interrupt_outlived_turn, valid_mutation_proofs,
    AdmittingParent, InputMarks, MutationProofs, ParentRefusal,
};
use cma_conversation_domain::mutation_purpose::{
    deadline_refuses_mutation, mutation_admits_context, mutation_answers_approval,
    mutation_needs_admission, mutation_retires_interrupt, valid_work_change, LoggedDelivery,
};

use crate::ids::AgentId;
use crate::sandbox::task_status::delivery_stage;
use crate::sandbox::{Agent, AgentLogEntry, AgentLogKind, Sandbox, SandboxStatus};

use super::{SandboxMutationGuard, SandboxStoreError};

/// One generation-fenced, all-or-nothing conversation mutation.
#[derive(Debug, Clone)]
pub struct AgentConversationMutation {
    /// Fresh settings-specific policy proof, absent for outcome recording.
    pub settings_fence: Option<std::sync::Arc<crate::sandbox::AgentSettingsFence>>,
    /// Ledger claim bound to the new runtime operation in this same transaction.
    pub command_claim: Option<crate::sandbox::agent_io::CommandClaim>,
    /// Opaque current resource permission; never attached to outcome evidence.
    pub execution_fence: Option<std::sync::Arc<crate::sandbox::agent_io::CommandExecutionFence>>,
    /// Exact immutable Trigger first-message binding and current store proof.
    pub trigger_execution_fence:
        Option<std::sync::Arc<crate::sandbox::agent_io::TriggerExecutionFence>>,
    /// Exact parent authority for newly admitted input; absent for runtime evidence.
    pub admission_guard: Option<SandboxMutationGuard>,
    pub expected_agent_revision: u64,
    pub expected_last_seq: u64,
    pub runtime_generation: u64,
    pub agent: Agent,
    pub appended_at: String,
    pub agent_logs: Vec<AgentLogKind>,
}

impl AgentConversationMutation {
    /// Whether this admits an answer to a pending approval. The runtime's
    /// own record of a resolved approval carries no admission guard.
    pub fn answers_approval(&self) -> bool {
        let resolves = self
            .agent_logs
            .iter()
            .any(|log| matches!(log, AgentLogKind::ApprovalResolved { .. }));
        mutation_answers_approval(self.admission_guard.is_some(), resolves)
    }

    /// Proposed retirement of the writer for an ended turn. The commit
    /// transaction must verify the exact expired dispatch and terminal log.
    pub fn ended_interrupt(current: &Agent, at: String) -> Option<Self> {
        use crate::sandbox::{AgentOperationFailure, AgentOperationKind, AgentStatus};
        let operation = current.conversation.operation.as_ref()?;
        let unconfirmed =
            operation.intent.kind() == AgentOperationKind::Interrupt && operation.blocks_dispatch();
        if !interrupt_outlived_turn(
            unconfirmed,
            current.status == AgentStatus::Ready,
            current.requested_stop_reason.is_some(),
            current.conversation.active_turn,
            current.conversation.runtime_generation,
            operation.runtime_generation,
        ) {
            return None;
        }
        let mut agent = current.clone();
        let retired = agent.conversation.operation.as_mut()?;
        retired
            .retire_lost_runtime(
                AgentOperationFailure::new(
                    "interrupt_target_ended",
                    "The turn ended before interrupt delivery could be confirmed.",
                    at.clone(),
                )
                .ok()?,
            )
            .ok()?;
        let delivery = AgentLogKind::OperationDeliveryChanged {
            operation_sequence: operation.sequence,
            operation: AgentOperationKind::Interrupt,
            state: retired.state,
        };
        agent.updated_at = at.clone();
        agent.revision = current.revision.checked_add(1)?;
        agent.conversation.last_seq = current.conversation.last_seq.checked_add(1)?;
        Some(Self {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: None,
            expected_agent_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            runtime_generation: operation.runtime_generation,
            agent,
            appended_at: at,
            agent_logs: vec![delivery],
        })
    }

    pub fn retires_ended_interrupt(&self) -> bool {
        let logged = match self.agent_logs.as_slice() {
            [AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation,
                state,
            }] => Some(LoggedDelivery {
                operation: *operation_sequence,
                interrupt: *operation == crate::sandbox::AgentOperationKind::Interrupt,
                stage: delivery_stage(*state),
            }),
            _ => None,
        };
        self.agent
            .conversation
            .operation
            .as_ref()
            .is_some_and(|operation| {
                let ended = operation
                    .failure
                    .as_ref()
                    .is_some_and(|failure| failure.code == "interrupt_target_ended");
                mutation_retires_interrupt(ended, operation.sequence, logged)
            })
    }

    pub fn is_managed_context_admission(&self) -> bool {
        self.agent
            .conversation
            .operation
            .as_ref()
            .is_some_and(|operation| {
                let refresh = matches!(
                    operation.intent,
                    crate::sandbox::AgentOperationIntent::RefreshContext { .. }
                );
                mutation_admits_context(
                    self.admission_guard.is_some(),
                    refresh,
                    delivery_stage(operation.state),
                )
            })
    }
}

/// Validate the parent read in the same transaction as the Agent mutation. A store
/// must also write-fence this parent when the guard is present.
#[doc(hidden)]
pub fn validate_agent_conversation_admission(
    current: &Agent,
    parent: Option<&Sandbox>,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let input = admits_input(current, mutation);
    let blocks = current
        .conversation
        .turn_timeout
        .as_ref()
        .is_some_and(|timeout| timeout.blocks_dispatch());
    let changed = current.conversation.turn_timeout != mutation.agent.conversation.turn_timeout;
    if deadline_refuses_mutation(blocks, input, changed) {
        return Err(SandboxStoreError::Conflict);
    }
    crate::sandbox::agent_preferences::validate_preferences_mutation(current, mutation)?;
    crate::sandbox::agent_managed_context::validate_mutation(current, mutation)?;
    crate::sandbox::agent_settings_validation::validate_settings_mutation(current, mutation)?;
    let skill_admission =
        crate::sandbox::agent_live_skills::is_install_admission(current, &mutation.agent);
    let active = matches!(parent.map(|p| p.status), Some(SandboxStatus::Active));
    let logged = skill_admission
        && mutation.agent_logs
            == vec![AgentLogKind::SkillInstallationChanged {
                skill_id: mutation
                    .agent
                    .work
                    .live_skills
                    .last()
                    .expect("validated")
                    .reference
                    .id
                    .as_str()
                    .into(),
                status: crate::sandbox::AgentSkillInstallStatus::Pending,
            }];
    let changes_work = current.work != mutation.agent.work;
    if !valid_work_change(changes_work, skill_admission, active, logged) {
        return Err(SandboxStoreError::Conflict);
    }
    let renames =
        current.conversation.preferences.title != mutation.agent.conversation.preferences.title;
    let admission = mutation_needs_admission(skill_admission, renames, input);
    let proofs = MutationProofs {
        settings: mutation.settings_fence.is_some(),
        execution: mutation.execution_fence.is_some(),
        trigger: mutation.trigger_execution_fence.is_some(),
        claim: mutation.command_claim.is_some(),
        guard: mutation.admission_guard.is_some(),
    };
    if !valid_mutation_proofs(proofs, admission) {
        return Err(SandboxStoreError::Conflict);
    }
    if let Some(fence) = &mutation.settings_fence {
        fence.validate_mutation(mutation)?;
    }
    let Some(guard) = mutation.admission_guard.as_ref() else {
        return if admission {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(())
        };
    };
    let parent = parent.ok_or(SandboxStoreError::Conflict)?;
    let queued_recovery = queued_dispatch_recovery(current, parent, mutation);
    // Recheck inside the dispatch transaction, even if a caller observed an
    // active parent before lifecycle work started. Legacy lifecycle queues do
    // not carry a common command claim and retain their existing admission.
    let admitting = AdmittingParent {
        same_parent: parent.id == current.sandbox_id
            && parent.owner == current.owner
            && parent.id == mutation.agent.sandbox_id
            && parent.owner == mutation.agent.owner,
        capturing: parent.lifecycle.checkpoint_capture.is_some(),
        unchanged: *guard == SandboxMutationGuard::capture(parent),
        active: parent.status == SandboxStatus::Active,
        transitional: matches!(
            parent.status,
            SandboxStatus::Pausing
                | SandboxStatus::Paused
                | SandboxStatus::Reviving
                | SandboxStatus::Rotating
        ),
    };
    let claimed = mutation.command_claim.is_some();
    admit_under_parent(admission, queued_recovery, claimed, admitting).map_err(|refusal| {
        match refusal {
            ParentRefusal::Conflict => SandboxStoreError::Conflict,
            ParentRefusal::CheckpointInProgress => SandboxStoreError::CheckpointInProgress,
        }
    })?;
    parent
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn queued_dispatch_recovery(
    current: &Agent,
    parent: &Sandbox,
    mutation: &AgentConversationMutation,
) -> bool {
    use crate::sandbox::QueuedMessageState;

    let Some(message) = current
        .conversation
        .queued_messages
        .iter()
        .find(|message| message.state != QueuedMessageState::Delivered)
    else {
        return false;
    };
    let Ok((mut expected, log)) = super::super::agent_operation_queue::propose_stale_queue_recovery(
        parent,
        current,
        message.sequence,
        &mutation.appended_at,
    ) else {
        return false;
    };
    let (Some(revision), Some(last_seq)) = (
        current.revision.checked_add(1),
        current.conversation.last_seq.checked_add(1),
    ) else {
        return false;
    };
    expected.revision = revision;
    expected.updated_at.clone_from(&mutation.appended_at);
    expected.conversation.last_seq = last_seq;
    mutation.agent == expected && mutation.agent_logs.as_slice() == [log]
}

fn admits_input(current: &Agent, mutation: &AgentConversationMutation) -> bool {
    let next = &mutation.agent.conversation;
    let previous = &current.conversation;
    let logged = mutation.agent_logs.iter().any(|kind| {
        matches!(
            kind,
            AgentLogKind::OwnerMessage { .. } | AgentLogKind::TurnStarted { .. }
        )
    });
    let queued = next.queued_messages.iter().any(|message| {
        !previous
            .queued_messages
            .iter()
            .any(|old| old.sequence == message.sequence)
    });
    let marks = |conversation: &crate::sandbox::ConversationState| InputMarks {
        operation: conversation
            .operation
            .as_ref()
            .map(|operation| operation.sequence),
        attempt: conversation
            .first_message
            .as_ref()
            .map(|message| (message.attempt, message.recovery_generation)),
    };
    admits_new_input(logged, queued, marks(previous), marks(next))
}

/// Durable agent conversation state and its gap-free semantic log.
#[async_trait]
pub trait AgentConversationStore: Send + Sync {
    /// Atomically publish a policy terminal and settle its exact command/lane.
    /// The durable action must remain replayable after checkpoint advancement.
    async fn commit_turn_timeout(
        &self,
        _settlement: &crate::sandbox::turn_timeout::TurnTimeoutSettlement,
    ) -> Result<(), SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "turn policy settlement is unsupported",
        ))
    }

    /// Settle a known-aborted output append without admitting new work. A store
    /// must verify the exact snapshot and normal-capacity refusal transactionally.
    async fn commit_agent_capacity_update(
        &self,
        _settlement: super::AgentConversationCapacitySettlement,
    ) -> Result<crate::sandbox::AgentUpdateOutcome, SandboxStoreError> {
        Err(SandboxStoreError::AgentLogCapacityExceeded)
    }

    /// Record a quiet original conversation under the exact current lifecycle lease.
    /// Implementations without a parent write fence must refuse this operation.
    async fn commit_agent_reopen_update(
        &self,
        _current: Agent,
        _previous: Option<super::AgentMessageCheckpoint>,
        _next: super::AgentMessageCheckpoint,
        _mutation: Option<AgentConversationMutation>,
        _guard: super::AgentReopenGuard,
    ) -> Result<crate::sandbox::AgentUpdateOutcome, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "durable reopen recording is unsupported",
        ))
    }

    /// Read the aggregate and private checkpoint atomically from one row/lock.
    async fn agent_message_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<Option<super::AgentMessageSnapshot>, SandboxStoreError>;

    async fn agent_message_checkpoint(
        &self,
        id: &AgentId,
    ) -> Result<Option<super::AgentMessageCheckpoint>, SandboxStoreError>;

    /// CAS the private checkpoint and, when present, semantic history in one transaction.
    /// Repeating the exact update ID/fingerprint returns the original bounded outcome.
    /// `AgentMessageUpdateUnpublished` guarantees this attempt did not reach publication.
    async fn commit_agent_message_update(
        &self,
        current: Agent,
        previous: Option<super::AgentMessageCheckpoint>,
        next: super::AgentMessageCheckpoint,
        mutation: Option<AgentConversationMutation>,
    ) -> Result<crate::sandbox::AgentUpdateOutcome, SandboxStoreError>;

    async fn commit_agent_conversation(
        &self,
        mutation: AgentConversationMutation,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError>;

    async fn pending_agent_approvals(
        &self,
        id: &AgentId,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError>;
}
