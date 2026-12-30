use cma_runtime_wire::agent::{AgentCloseRequest, AgentSlot};
use cma_runtime_wire::agent_process_identity::AgentProcessAction;
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde::{Deserialize, Serialize};

use crate::agent_log_records::AgentLogKind;
use crate::agent_observation_records::AgentObservations;
use crate::agent_operation::AgentOperationRecord;
use crate::agent_preference_record::AgentPreferences;
use crate::agent_setting_record::AgentSettings;
use crate::agent_skill_status::AgentSkillInstallStatus;
use crate::agent_work::{AgentEffect, AgentWorkState};
use crate::capabilities::{RuntimeCapabilities, RuntimeCapability};
use crate::first_message::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord};
use crate::lease::ActiveOpLease;
use crate::profiles::AgentProfileSnapshot;
use crate::queued_message::{QueuedAgentMessage, MAX_QUEUED_AGENT_MESSAGES};
use crate::retained_operation_recovery::{retained_recovery, RecoveryAction, ReplayEvidence};
use crate::status::{AgentStatus, WorktreeStatus};
use crate::turn_timeout::{TurnTimeout, TurnTimeoutAgent, TurnTimeoutAgentView};
use crate::typed_failure::TypedFailure;
use crate::worktree::Worktree;
use crate::SandboxModelError;

pub use crate::provenance_records::AgentOrigin;
pub use crate::store::AgentStopReason;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversationState {
    #[serde(default, skip_serializing_if = "AgentObservations::is_empty")]
    pub observations: AgentObservations,
    /// Durable owner overrides; published profiles and open receipt identities stay immutable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<AgentSettings>,
    #[serde(default, skip_serializing_if = "AgentPreferences::is_empty")]
    pub preferences: AgentPreferences,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub managed_guidance_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_generation: Option<u64>,
    pub last_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_message: Option<FirstMessageRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_turn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_timeout: Option<TurnTimeout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<AgentOperationRecord>,
    #[serde(default)]
    pub queued_messages: Vec<QueuedAgentMessage>,
}

impl ConversationState {
    /// Settle the current turn and return the event for the caller's guarded publication.
    pub fn interrupt_active_turn(&mut self) -> Option<AgentLogKind> {
        let turn_sequence = self.active_turn.take()?;
        let terminal = AgentLogKind::TurnInterrupted { turn_sequence };
        if let Some(task) = self.observations.task_acceptance.as_mut() {
            task.observe_execution(Some(turn_sequence), std::slice::from_ref(&terminal));
        }
        Some(terminal)
    }

    /// Forget a write whose outcome only the runtime being left could report.
    pub fn drop_unresolved_operation(&mut self) {
        if self
            .operation
            .as_ref()
            .is_some_and(AgentOperationRecord::blocks_dispatch)
        {
            self.operation = None;
        }
    }

    /// Fail a first message that was attempted and that the runtime being left
    /// can no longer complete. One still queued is delivered after the reopen.
    pub fn fail_interrupted_first_message(
        &mut self,
        at: &str,
    ) -> Result<Option<AgentLogKind>, SandboxModelError> {
        let attempted = |first: &&mut FirstMessageRecord| {
            !first.is_terminal() && first.state != FirstMessageDelivery::Queued
        };
        let Some(first) = self.first_message.as_mut().filter(attempted) else {
            return Ok(None);
        };
        let detail = "the first-message turn was interrupted";
        first.fail(FirstMessageFailure::new(
            "agent_turn_failed",
            detail,
            false,
            at,
        )?)?;
        Ok(Some(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        }))
    }
}

pub fn profile_agent_creation_key(workspace_id: &WorkspaceId, index: u16) -> String {
    format!("workspace-profile:{workspace_id}:{index}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub id: AgentId,
    pub worktree_id: WorktreeId,
    pub workspace_id: WorkspaceId,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub creation_key: String,
    pub creation_fingerprint: String,
    pub profile: AgentProfileSnapshot,
    /// Runtime abilities granted when the Agent was admitted. This set is
    /// durable and never expands when a later runtime advertises more.
    #[serde(default)]
    pub capabilities: RuntimeCapabilities,
    pub status: AgentStatus,
    pub conversation: ConversationState,
    pub work: AgentWorkState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
    /// Durable owner intent consumed when the worker publishes `Stopped`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_stop_reason: Option<AgentStopReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<AgentStopReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
    pub origin: AgentOrigin,
    pub revision: u64,
}

impl Agent {
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.work.operation_lease()
    }

    /// The last allocated lifecycle fence, including after the operation settles.
    pub fn operation_fence(&self) -> u64 {
        self.work.operation_fence()
    }

    /// Attach the operation custody read with this Agent by the store.
    pub fn hydrate_operation_lease(&mut self, lease: Option<ActiveOpLease>) {
        self.work.hydrate_operation_lease(lease);
    }

    /// Load the guarded fence even when the stored operation is settled.
    pub fn hydrate_operation_fence(&mut self, fence: u64) {
        self.work.hydrate_operation_fence(fence);
    }

    pub fn validate_for_admission(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        self.validate_lineage(worktree)?;
        if worktree.base_commit.is_empty() && !self.has_no_runtime_effects() {
            return Err(SandboxModelError::invalid_value("agent.bootstrap"));
        }
        if worktree.status != WorktreeStatus::Creating
            || worktree.agent_id.as_ref() != Some(&self.id)
            || self.status != AgentStatus::Starting
            || self.revision != 1
            || self.creation_key.trim().is_empty()
            || self.creation_key.len() > 256
            || self.creation_fingerprint.len() != 64
            || !self
                .creation_fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || !self.capabilities.supports(RuntimeCapability::Conversation)
            || self.failure.is_some()
            || self.conversation.conversation_id.is_some()
            || self.conversation.runtime_generation.is_some()
            || self.conversation.last_seq != 1
            || self.conversation.active_turn.is_some()
            || self.conversation.turn_timeout.is_some()
            || self.conversation.settings.is_some()
            || !self.conversation.preferences.is_empty()
            || self.conversation.managed_guidance_revision != 0
            || !self.conversation.observations.is_empty()
            || self.conversation.operation.is_some()
            || !self.conversation.queued_messages.is_empty()
            || self.work.next_fence == 0
            || self.work.resolved_skills.is_some()
            || !self.work.worktree_recoveries.is_empty()
        {
            return Err(SandboxModelError::invalid_value("agent.admission"));
        }
        if let Some(first_message) = self.conversation.first_message.as_ref() {
            first_message.validate()?;
        }
        Ok(())
    }

    pub fn validate_prerequisites(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        self.validate_lineage(worktree)?;
        if worktree.status != WorktreeStatus::Ready {
            return Err(SandboxModelError::Prerequisite {
                resource: "agent",
                detail: "worktree is not ready",
            });
        }
        if worktree.agent_id.as_ref() != Some(&self.id) {
            return Err(SandboxModelError::Prerequisite {
                resource: "agent",
                detail: "worktree is already assigned",
            });
        }
        if self.revision == 0 || self.work.next_fence == 0 {
            return Err(SandboxModelError::invalid_value("agent.revision"));
        }
        self.validate_conversation()?;
        Ok(())
    }

    pub fn validate_conversation(&self) -> Result<(), SandboxModelError> {
        self.validate_worktree_recoveries()?;
        if self
            .conversation
            .turn_timeout
            .as_ref()
            .is_some_and(|timeout| {
                timeout.validate().is_err() || !timeout.binding().matches_incarnation(self)
            })
        {
            return Err(SandboxModelError::invalid_value("agent.turn_timeout"));
        }
        let identity_shape = match (
            self.conversation.conversation_id.as_deref(),
            self.conversation.runtime_generation,
        ) {
            (None, None) => true,
            (Some(id), Some(generation)) => {
                !id.trim().is_empty() && id.len() <= 512 && generation > 0
            }
            _ => false,
        };
        let requires_identity =
            matches!(
                self.status,
                AgentStatus::Ready
                    | AgentStatus::Working
                    | AgentStatus::WaitingApproval
                    | AgentStatus::Paused
            ) || (matches!(self.status, AgentStatus::Stopped | AgentStatus::Deleted)
                && self.ready_at.is_some());
        let queue_is_valid = self.conversation.queued_messages.len() <= MAX_QUEUED_AGENT_MESSAGES
            && self
                .conversation
                .queued_messages
                .iter()
                .enumerate()
                .all(|(index, message)| {
                    message.validate().is_ok()
                        && (index == 0
                            || self.conversation.queued_messages[index - 1].sequence
                                < message.sequence)
                });
        if self
            .conversation
            .settings
            .as_ref()
            .is_some_and(|settings| settings.validate().is_err())
            || self.conversation.preferences.validate().is_err()
            || !identity_shape
            || (requires_identity && self.conversation.conversation_id.is_none())
            || self
                .conversation
                .active_turn
                .is_some_and(|turn| turn == 0 || self.status == AgentStatus::Ready)
            || !queue_is_valid
            || self
                .conversation
                .first_message
                .as_ref()
                .is_some_and(|record| record.validate().is_err())
            || self.conversation.operation.as_ref().is_some_and(|record| {
                record.validate().is_err() || record.sequence > self.conversation.last_seq
            })
        {
            return Err(SandboxModelError::invalid_value("agent.conversation"));
        }
        Ok(())
    }

    pub fn transition(
        &mut self,
        next: AgentStatus,
        at: String,
        reason: Option<AgentStopReason>,
    ) -> Result<(), SandboxModelError> {
        if (next == AgentStatus::Stopped) != reason.is_some() {
            return Err(SandboxModelError::invalid_value("agent.stop_reason"));
        }
        if next == AgentStatus::Stopped
            && self
                .requested_stop_reason
                .as_ref()
                .is_some_and(|requested| Some(requested) != reason.as_ref())
        {
            return Err(SandboxModelError::invalid_value("agent.stop_reason"));
        }
        let status = self.status.transition(next)?;
        if next == AgentStatus::Ready
            && (self.conversation.conversation_id.is_none()
                || self.conversation.runtime_generation.is_none())
        {
            return Err(SandboxModelError::invalid_value("agent.conversation_id"));
        }
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("agent.revision"))?;
        self.status = status;
        self.updated_at = at.clone();
        match next {
            AgentStatus::Ready if self.ready_at.is_none() => self.ready_at = Some(at),
            AgentStatus::Stopped => {
                self.requested_stop_reason = None;
                self.stop_reason = reason;
                self.stopped_at = Some(at);
            }
            AgentStatus::Deleted => self.deleted_at = Some(at),
            _ => {}
        }
        self.revision = revision;
        Ok(())
    }

    /// Persist stop intent and fence prior lifecycle authority without publishing `Stopped`.
    pub fn request_stop(
        &mut self,
        reason: AgentStopReason,
        at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.status.is_live()
            || self.requested_stop_reason.is_some()
            || self.stop_reason.is_some()
        {
            return Err(SandboxModelError::invalid_value(
                "agent.requested_stop_reason",
            ));
        }
        self.transition(AgentStatus::Stopping, at, None)?;
        self.requested_stop_reason = Some(reason);
        self.fail_pending_skill_for_stop();
        Ok(())
    }

    /// A stopping Agent can no longer confirm its unconfirmed live skill.
    pub fn fail_pending_skill_for_stop(&mut self) {
        if self.status != AgentStatus::Stopping {
            return;
        }
        if let Some(skill) = self
            .work
            .live_skills
            .last_mut()
            .filter(|s| s.status == AgentSkillInstallStatus::Pending)
        {
            skill.status = AgentSkillInstallStatus::Failed;
            skill.error = Some("agent_stopped_before_skill_confirmation".into());
        }
    }

    /// Schedule terminal cleanup without publishing `Deleted`.
    pub fn request_delete(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.transition(AgentStatus::Deleting, at, None)
    }

    pub fn fail(&mut self, failure: TypedFailure, at: String) -> Result<(), SandboxModelError> {
        if self.status != AgentStatus::Starting
            || failure.class.trim().is_empty()
            || failure.detail.trim().is_empty()
        {
            return Err(SandboxModelError::invalid_value("agent.failure"));
        }
        self.status = self.status.transition(AgentStatus::Failed)?;
        self.failure = Some(failure);
        self.updated_at = at;
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("agent.revision"))?;
        Ok(())
    }

    /// Select the process named by the admitted Open, including an uncertain Open
    /// that still needs cleanup. The initial incarnation keeps its legacy ID.
    pub fn close_process_request(&self) -> Result<AgentCloseRequest, SandboxModelError> {
        let incarnation = self
            .open_process_incarnation()?
            .ok_or_else(|| SandboxModelError::invalid_value("agent.work.open_process"))?;
        Ok(AgentCloseRequest::new(
            AgentProcessAction::Close.operation_id(self.id.as_str(), incarnation),
            AgentSlot::new(self.id.as_str()),
        ))
    }

    fn open_process_incarnation(&self) -> Result<Option<u64>, SandboxModelError> {
        let mut opens = self
            .work
            .receipts
            .iter()
            .filter(|receipt| receipt.effect == AgentEffect::OpenConversation)
            .map(|receipt| receipt.operation_id.as_str())
            .chain(
                self.work
                    .cleanup_debt
                    .iter()
                    .filter(|debt| debt.is_open())
                    .map(|debt| debt.operation_id.as_str()),
            );
        let invalid = || SandboxModelError::invalid_value("agent.work.open_process");
        let Some(operation) = opens.next() else {
            return Ok(None);
        };
        if opens.next().is_some() {
            return Err(invalid());
        }
        AgentProcessAction::Open
            .incarnation(self.id.as_str(), operation)
            .map(Some)
            .ok_or_else(invalid)
    }

    fn validate_lineage(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        if worktree.id != self.worktree_id
            || worktree.workspace_id != self.workspace_id
            || worktree.sandbox_id != self.sandbox_id
            || worktree.owner != self.owner
        {
            return Err(SandboxModelError::Prerequisite {
                resource: "agent",
                detail: "worktree lineage does not match",
            });
        }
        Ok(())
    }
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl Agent {
    pub fn selected_model(&self) -> Option<String> {
        let model = self.settings().model;
        (!model.is_empty()).then_some(model)
    }

    pub fn settings(&self) -> AgentSettings {
        self.conversation
            .settings
            .clone()
            .unwrap_or_else(|| AgentSettings {
                // Legacy profiles may defer model choice to the runtime. Empty model
                // accurately represents that state; updates always name an exact model.
                model: self.profile.content.model.clone().unwrap_or_default(),
                reasoning_effort: self.profile.content.thinking_effort,
                permission_mode: self.profile.content.permission_level,
                system_prompt: None,
            })
    }

    pub fn settings_pending(&self) -> bool {
        self.conversation.operation.as_ref().is_some_and(|op| {
            matches!(
                retained_recovery(op.intent.kind(), op.state, ReplayEvidence::Pending),
                RecoveryAction::ReplaySettings
            )
        })
    }
}

impl Agent {
    pub fn system_prompt(&self) -> &str {
        self.conversation
            .settings
            .as_ref()
            .and_then(|settings| settings.system_prompt.as_deref())
            .unwrap_or(&self.profile.content.system_prompt)
    }
}

impl Agent {
    pub fn managed_context_for_replay(&self) -> Option<&AgentOperationRecord> {
        self.conversation.operation.as_ref().filter(|op| {
            matches!(
                retained_recovery(op.intent.kind(), op.state, ReplayEvidence::Pending),
                RecoveryAction::ReplayContext
            )
        })
    }
}

impl Agent {
    /// Every runtime mutation records debt before dispatch. Absence of both debt
    /// and receipts on this lifecycle reservation proves there is nothing to remove.
    pub fn has_no_runtime_effects(&self) -> bool {
        matches!(self.origin, AgentOrigin::Lifecycle { .. })
            && self.work.receipts.is_empty()
            && self.work.cleanup_debt.is_empty()
            && self.work.resolved_skills.is_none()
            && self.work.warm_conversation_id.is_none()
            && self.work.live_skills.is_empty()
            && self.conversation.conversation_id.is_none()
            && self.conversation.runtime_generation.is_none()
            && self.conversation.active_turn.is_none()
            && self.conversation.operation.is_none()
            && self.conversation.queued_messages.is_empty()
            && self.ready_at.is_none()
    }
}

impl TurnTimeoutAgent for Agent {
    fn timeout_agent(&self) -> TurnTimeoutAgentView<'_> {
        TurnTimeoutAgentView {
            id: &self.id,
            creation_key: &self.creation_key,
            creation_fingerprint: &self.creation_fingerprint,
            active_turn: self.conversation.active_turn,
            runtime_generation: self.conversation.runtime_generation,
            conversation_id: self.conversation.conversation_id.as_deref(),
            status: self.status,
            stop_requested: self.requested_stop_reason.is_some(),
        }
    }
}

impl Agent {
    /// Only an absent turn timeout or a validated `Terminal` or `Superseded`
    /// timeout bound to this Agent's incarnation allows purging a retired
    /// Sandbox. Open, malformed, or incarnation-mismatched timeouts fail closed.
    pub fn blocks_retired_sandbox_purge(&self) -> bool {
        let Some(timeout) = self.conversation.turn_timeout.as_ref() else {
            return false;
        };
        !(timeout.validate().is_ok()
            && timeout.binding().matches_incarnation(self)
            && !timeout.is_open())
    }
}
