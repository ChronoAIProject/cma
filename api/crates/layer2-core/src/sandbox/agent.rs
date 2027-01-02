use super::AgentEffect;

#[path = "owner_agent_stop.rs"]
mod owner_agent_stop;
use cma_operation_runner::agent_model_validation::{
    AgentAdmissionHeader, AgentAdmissionTail, AgentConversationRead, AgentConversationShape,
    AgentPrerequisite, AgentWorktreeLineage, agent_admission_header, agent_admission_tail,
    agent_bootstrap_allows, agent_conversation_checks, agent_conversation_identity,
    agent_operation_position, agent_prerequisite, agent_validation_queue, agent_worktree_lineage,
};
use cma_sandbox_domain::agent_transition::agent_failure_write;
use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use crate::profiles::AgentProfileSnapshot;
use crate::{RuntimeCapabilities, RuntimeCapability};

use super::{
    AgentOperationRecord, AgentStatus, AgentWorkState, FirstMessageRecord, QueuedAgentMessage,
    SandboxModelError, TypedFailure, Worktree, MAX_QUEUED_AGENT_MESSAGES,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversationState {
    #[serde(default, skip_serializing_if = "super::AgentObservations::is_empty")]
    pub observations: super::AgentObservations,
    /// Durable owner overrides; published profiles and open receipt identities stay immutable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<super::AgentSettings>,
    #[serde(default, skip_serializing_if = "super::AgentPreferences::is_empty")]
    pub preferences: super::AgentPreferences,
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
    pub turn_timeout: Option<super::turn_timeout::TurnTimeout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<AgentOperationRecord>,
    #[serde(default)]
    pub queued_messages: Vec<QueuedAgentMessage>,
}

impl ConversationState {
    /// Settle the current turn and return the event for the caller's guarded publication.
    pub fn interrupt_active_turn(&mut self) -> Option<super::AgentLogKind> {
        let turn_sequence = self.active_turn.take()?;
        let terminal = super::AgentLogKind::TurnInterrupted { turn_sequence };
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
    ) -> Result<Option<super::AgentLogKind>, super::SandboxModelError> {
        let attempted = |first: &&mut FirstMessageRecord| {
            !first.is_terminal() && first.state != super::FirstMessageDelivery::Queued
        };
        let Some(first) = self.first_message.as_mut().filter(attempted) else {
            return Ok(None);
        };
        let detail = "the first-message turn was interrupted";
        first.fail(super::FirstMessageFailure::new(
            "agent_turn_failed",
            detail,
            false,
            at,
        )?)?;
        Ok(Some(super::AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStopReason {
    Owner,
    Operator,
    RuntimeLost,
    SandboxRetired,
    BindingRetired,
    Failed,
}

impl AgentStopReason {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Operator => "operator",
            Self::RuntimeLost => "runtime_lost",
            Self::SandboxRetired => "sandbox_retired",
            Self::BindingRetired => "binding_retired",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentOrigin {
    Manual,
    Lifecycle {
        operation_id: String,
    },
    WorkspaceProfile {
        index: u16,
    },
    Trigger {
        trigger_id: String,
        launch_id: String,
    },
}

pub(crate) fn profile_agent_creation_key(workspace_id: &WorkspaceId, index: u16) -> String {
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
    pub fn operation_lease(&self) -> Option<&super::lifecycle::ActiveOpLease> {
        self.work.op_lease.as_ref()
    }

    /// The last allocated lifecycle fence, including after the operation settles.
    pub fn operation_fence(&self) -> u64 {
        self.work.operation_fence
    }

    /// Attach the operation custody read with this Agent by the store.
    pub fn hydrate_operation_lease(&mut self, lease: Option<super::lifecycle::ActiveOpLease>) {
        if let Some(lease) = &lease {
            self.hydrate_operation_fence(lease.op_fence);
        }
        self.work.op_lease = lease;
    }

    /// Load the guarded fence even when the stored operation is settled.
    pub fn hydrate_operation_fence(&mut self, fence: u64) {
        self.work.operation_fence = self.work.operation_fence.max(fence);
    }

    // formal: open — The Agent model combines exact lineage, bootstrap, header and tail decisions.
    // Preference, observations and first-message validation keep the original reached records and errors.
    pub fn validate_for_admission(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        self.validate_lineage(worktree)?;
        if !agent_bootstrap_allows(&worktree.base_commit, || self.has_no_runtime_effects()) {
            return Err(SandboxModelError::invalid_value("agent.bootstrap"));
        }
        let conversation = &self.conversation;
        if !agent_admission_header(
            worktree.status,
            worktree.agent_id.as_ref().map(AgentId::as_str),
            AgentAdmissionHeader {
                status: self.status,
                id: self.id.as_str(),
                revision: self.revision,
                key: &self.creation_key,
                fingerprint: &self.creation_fingerprint,
                conversation_supported: self.capabilities.supports(RuntimeCapability::Conversation),
                failure_present: self.failure.is_some(),
                conversation: conversation.conversation_id.as_deref(),
                generation: conversation.runtime_generation,
                last_seq: conversation.last_seq,
                active_turn: conversation.active_turn,
                timeout_present: conversation.turn_timeout.is_some(),
                settings_present: conversation.settings.is_some(),
            },
        ) || !conversation
            .preferences
            .valid_at_admission(&self.origin, self.title.as_deref())
            || !agent_admission_tail(AgentAdmissionTail {
                guidance_revision: conversation.managed_guidance_revision,
                observations_empty: conversation.observations.is_empty(),
                operation_present: conversation.operation.is_some(),
                queue_len: conversation.queued_messages.len(),
                next_fence: self.work.next_fence,
                skills_resolved: self.work.resolved_skills.is_some(),
                recovery_len: self.work.worktree_recoveries.len(),
            })
        {
            return Err(SandboxModelError::invalid_value("agent.admission"));
        }
        if let Some(first_message) = conversation.first_message.as_ref() {
            first_message.validate()?;
        }
        Ok(())
    }

    // formal: open — Read the original lineage before choosing the precise prerequisite refusal.
    // Only the Runner's ReadConversation outcome calls the shared conversation validator.
    pub fn validate_prerequisites(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        self.validate_lineage(worktree)?;
        match agent_prerequisite(
            worktree.status,
            worktree.agent_id.as_ref().map(AgentId::as_str),
            self.id.as_str(),
            self.revision,
            self.work.next_fence,
        ) {
            AgentPrerequisite::WorktreeNotReady => Err(SandboxModelError::Prerequisite {
                resource: "agent",
                detail: "worktree is not ready",
            }),
            AgentPrerequisite::WorktreeNotAssigned => Err(SandboxModelError::Prerequisite {
                resource: "agent",
                detail: "worktree is already assigned",
            }),
            AgentPrerequisite::Revision => Err(SandboxModelError::invalid_value("agent.revision")),
            AgentPrerequisite::ReadConversation => self.validate_conversation(),
        }
    }

    // formal: open — Keep the exact Worktree error, then the timeout error, then the original
    // conversation error. The Runner validates the actual identity and ordered queue and selects
    // the original reached subvalidators.
    pub fn validate_conversation(&self) -> Result<(), SandboxModelError> {
        self.validate_worktree_recoveries()?;
        let conversation = &self.conversation;
        if conversation.turn_timeout.as_ref().is_some_and(|timeout| {
            timeout.validate().is_err() || !timeout.binding().matches_incarnation(self)
        }) {
            return Err(SandboxModelError::invalid_value("agent.turn_timeout"));
        }
        let identity_valid = agent_conversation_identity(
            self.status,
            self.ready_at.as_deref(),
            conversation.conversation_id.as_deref(),
            conversation.runtime_generation,
        );
        let queue_valid = agent_validation_queue(
            &conversation.queued_messages,
            MAX_QUEUED_AGENT_MESSAGES,
            |message| message.validate().ok().map(|()| message.sequence),
        );
        if !agent_conversation_checks(
            AgentConversationShape {
                status: self.status,
                identity_valid,
                turn: conversation.active_turn,
                queue_valid,
            },
            |slot| match slot {
                AgentConversationRead::Settings => conversation
                    .settings
                    .as_ref()
                    .is_none_or(|record| record.validate().is_ok()),
                AgentConversationRead::Preferences => conversation.preferences.validate().is_ok(),
                AgentConversationRead::FirstMessage => conversation
                    .first_message
                    .as_ref()
                    .is_none_or(|record| record.validate().is_ok()),
                AgentConversationRead::Operation => {
                    conversation.operation.as_ref().is_none_or(|record| {
                        record.validate().is_ok()
                            && agent_operation_position(record.sequence, conversation.last_seq)
                    })
                }
            },
        ) {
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
            .filter(|s| s.status == super::AgentSkillInstallStatus::Pending)
        {
            skill.status = super::AgentSkillInstallStatus::Failed;
            skill.error = Some("agent_stopped_before_skill_confirmation".into());
        }
    }

    /// Schedule terminal cleanup without publishing `Deleted`.
    pub fn request_delete(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.transition(AgentStatus::Deleting, at, None)
    }

    // formal: open — Apply the Sandbox Domain failure write, including the original
    // partial update before revision overflow. The direct witness is agent_fail_keeps_the_preexisting_revision_refusal_order.
    pub fn fail(&mut self, failure: TypedFailure, at: String) -> Result<(), SandboxModelError> {
        let (status, revision) =
            agent_failure_write(self.status, &failure.class, &failure.detail, self.revision)?;
        self.status = status;
        self.failure = Some(failure);
        self.updated_at = at;
        self.revision = revision?;
        Ok(())
    }

    /// Select the process named by the admitted Open, including an uncertain Open
    /// that still needs cleanup. The initial incarnation keeps its legacy ID.
    pub fn close_process_request(
        &self,
    ) -> Result<layer3_adapter::AgentCloseRequest, SandboxModelError> {
        use layer3_adapter::{AgentCloseRequest, AgentProcessAction, AgentSlot};

        let incarnation = self
            .open_process_incarnation()?
            .ok_or_else(|| SandboxModelError::invalid_value("agent.work.open_process"))?;
        Ok(AgentCloseRequest::new(
            AgentProcessAction::Close.operation_id(self.id.as_str(), incarnation),
            AgentSlot::new(self.id.as_str()),
        ))
    }

    pub(super) fn open_process_incarnation(&self) -> Result<Option<u64>, SandboxModelError> {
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
        layer3_adapter::AgentProcessAction::Open
            .incarnation(self.id.as_str(), operation)
            .map(Some)
            .ok_or_else(invalid)
    }

    // formal: open — Project the original Agent and Worktree lineage and keep the exact prerequisite.
    fn validate_lineage(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        if !agent_worktree_lineage(
            AgentWorktreeLineage {
                worktree: self.worktree_id.as_str(),
                workspace: self.workspace_id.as_str(),
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
            },
            AgentWorktreeLineage {
                worktree: worktree.id.as_str(),
                workspace: worktree.workspace_id.as_str(),
                sandbox: worktree.sandbox_id.as_str(),
                owner: worktree.owner.as_str(),
            },
        ) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_writes_the_starting_class_and_detail_and_refuses_other_inputs() {
        let mut ready = crate::sandbox::tests::agent();
        ready.status = AgentStatus::Ready;
        let updated_at = ready.updated_at.clone();
        let revision = ready.revision;
        assert!(ready
            .fail(
                TypedFailure {
                    class: "startup".into(),
                    detail: "blocked".into(),
                },
                "2026-01-02T00:00:00Z".into(),
            )
            .is_err());
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.revision, revision);
        assert!(ready.failure.is_none());
        assert_eq!(ready.updated_at, updated_at);

        let mut blank_class = crate::sandbox::tests::agent();
        assert!(blank_class
            .fail(
                TypedFailure {
                    class: " ".into(),
                    detail: "blocked".into(),
                },
                "2026-01-02T00:00:00Z".into(),
            )
            .is_err());
        assert_eq!(blank_class.status, AgentStatus::Starting);
        assert_eq!(blank_class.revision, 1);
        assert!(blank_class.failure.is_none());

        let mut blank_detail = crate::sandbox::tests::agent();
        assert!(blank_detail
            .fail(
                TypedFailure {
                    class: "startup".into(),
                    detail: "\n".into(),
                },
                "2026-01-02T00:00:00Z".into(),
            )
            .is_err());
        assert_eq!(blank_detail.status, AgentStatus::Starting);
        assert!(blank_detail.failure.is_none());

        let mut starting = crate::sandbox::tests::agent();
        starting.revision = 4;
        assert!(starting
            .fail(
                TypedFailure {
                    class: "startup".into(),
                    detail: "blocked".into(),
                },
                "2026-01-02T00:00:01Z".into(),
            )
            .is_ok());
        assert_eq!(starting.status, AgentStatus::Failed);
        assert_eq!(starting.revision, 5);
        let failure = starting.failure.as_ref().unwrap();
        assert_eq!(failure.class, "startup");
        assert_eq!(failure.detail, "blocked");
        assert_eq!(starting.updated_at, "2026-01-02T00:00:01Z");

        let mut last = crate::sandbox::tests::agent();
        last.revision = u64::MAX;
        assert!(last
            .fail(
                TypedFailure {
                    class: "startup".into(),
                    detail: "blocked".into(),
                },
                "2026-01-02T00:00:02Z".into(),
            )
            .is_err());
        assert_eq!(last.revision, u64::MAX);
        assert_eq!(last.status, AgentStatus::Failed);
        let written = last.failure.as_ref().unwrap();
        assert_eq!(written.class, "startup");
        assert_eq!(written.detail, "blocked");
        assert_eq!(last.updated_at, "2026-01-02T00:00:02Z");
    }
}

#[cfg(test)]
#[path = "agent_model_validation_tests.rs"]
mod model_validation_tests;

#[cfg(test)]
#[test]
fn agent_fail_keeps_the_preexisting_revision_refusal_order() {
    use crate::sandbox::command_test_support::agent;

    let failure = TypedFailure {
        class: "original class".into(),
        detail: "original detail".into(),
    };
    let mut current = agent("agt_fail", "wkt", "wks", "sb", "owner", AgentStatus::Ready);
    current.revision = u64::MAX;
    let unchanged = current.clone();
    assert_eq!(
        current.fail(failure.clone(), "time".into()),
        Err(SandboxModelError::invalid_value("agent.failure")),
    );
    assert_eq!(current, unchanged);

    current.status = AgentStatus::Starting;
    let mut expected = current.clone();
    expected.status = AgentStatus::Failed;
    expected.failure = Some(failure.clone());
    expected.updated_at = "time".into();
    assert_eq!(
        current.fail(failure.clone(), "time".into()),
        Err(SandboxModelError::invalid_value("agent.revision")),
    );
    assert_eq!(current, expected);

    current.status = AgentStatus::Starting;
    current.revision = 4;
    assert_eq!(current.fail(failure.clone(), "later".into()), Ok(()));
    assert_eq!(current.status, AgentStatus::Failed);
    assert_eq!(current.revision, 5);
    assert_eq!(current.failure, Some(failure));
    assert_eq!(current.updated_at, "later");
}
