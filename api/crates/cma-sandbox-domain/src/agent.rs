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
use crate::agent_work::AgentWorkState;
use crate::capabilities::{RuntimeCapabilities, RuntimeCapability};
use crate::first_message::delivery::{delivery_progress, DeliveryStep};
use crate::first_message::{FirstMessageFailure, FirstMessageRecord};
use crate::lease::ActiveOpLease;
use crate::profiles::AgentProfileSnapshot;
use crate::queued_message::QueuedAgentMessage;
use crate::status::AgentStatus;
use crate::turn_timeout::{TurnTimeout, TurnTimeoutAgent, TurnTimeoutAgentView};
use crate::typed_failure::TypedFailure;
use crate::worktree::Worktree;
use crate::SandboxModelError;

pub mod admission;
pub mod checkout;
pub mod discovery;
pub mod lifecycle;
pub mod owner_stop;
pub mod recovery;
pub mod restart;
pub mod selection;
use admission::{
    matching_lineage, new_agent_admitted, retained_timeout, startup_prerequisites,
    stored_conversation, timeout_blocks_purge, EarlierRecords, NewAgent, RecordLineage,
    RetainedConversation, StoredParts, TimeoutCheck, WorktreeAssignment,
};
use lifecycle::{
    interrupted_turn, open_process_operation, stop_fails_skill, stop_request_admitted,
};
use selection::{
    context_awaits_replay, effective_prompt, effective_settings, named_model,
    settings_await_replay, ProfileDefaults, SettingsView,
};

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
    #[serde(default, skip_serializing_if = "lifecycle::counter_unset")]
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
    // formal: core — Store the remaining turn and record the interruption of the ended one. | agent::lifecycle::interrupted_turn
    pub fn interrupt_active_turn(&mut self) -> Option<AgentLogKind> {
        let settlement = interrupted_turn(self.active_turn);
        self.active_turn = settlement.active;
        let turn_sequence = settlement.ended?;
        let terminal = AgentLogKind::TurnInterrupted { turn_sequence };
        if let Some(task) = self.observations.task_acceptance.as_mut() {
            task.observe_execution(Some(turn_sequence), std::slice::from_ref(&terminal));
        }
        Some(terminal)
    }

    /// Forget a write whose outcome only the runtime being left could report.
    // formal: core — Remove the stored operation while it still holds dispatch. | agent_operation_delivery::permits_operation_delivery
    pub fn drop_unresolved_operation(&mut self) {
        let unresolved = match self.operation.as_ref() {
            Some(operation) => operation.blocks_dispatch(),
            None => false,
        };
        if unresolved {
            self.operation = None;
        }
    }

    /// Fail a first message that was attempted and that the runtime being left
    /// can no longer complete. One still queued is delivered after the reopen.
    // formal: core — Fail the first message only from a state that can still fail. | first_message::delivery::delivery_progress
    pub fn fail_interrupted_first_message(
        &mut self,
        at: &str,
    ) -> Result<Option<AgentLogKind>, SandboxModelError> {
        let Some(first) = self.first_message.as_mut() else {
            return Ok(None);
        };
        if delivery_progress(first.state, DeliveryStep::Fail).is_err() {
            return Ok(None);
        }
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

// formal: no decision — Join the Workspace and the index of the profile entry into one key.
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
    // formal: no decision — Borrow the operation lease of the work state.
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.work.operation_lease()
    }

    /// The last allocated lifecycle fence, including after the operation settles.
    // formal: no decision — Read the operation fence of the work state.
    pub fn operation_fence(&self) -> u64 {
        self.work.operation_fence()
    }

    /// Attach the operation custody read with this Agent by the store.
    // formal: core — Pass the observed lease to the retained work state. | agent_work::fence::retained_operation_fence
    pub fn hydrate_operation_lease(&mut self, lease: Option<ActiveOpLease>) {
        self.work.hydrate_operation_lease(lease);
    }

    /// Load the guarded fence even when the stored operation is settled.
    // formal: core — Pass the observed fence to the retained work state. | agent_work::fence::hydrated_operation_fence
    pub fn hydrate_operation_fence(&mut self, fence: u64) {
        self.work.hydrate_operation_fence(fence);
    }

    // formal: core — Check the lineage, then the new record, then the message it starts with. | agent::admission::new_agent_admitted
    pub fn validate_for_admission(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        self.validate_for_admission_with_title(worktree, |_| None)
    }

    /// Validate admission with the original title cleanup supplied by the caller.
    // formal: core — Check lineage and the exact original title pair before accepting the new Agent. | agent::admission::new_agent_admitted
    pub fn validate_for_admission_with_title(
        &self,
        worktree: &Worktree,
        clean_title: impl FnOnce(&str) -> Option<String>,
    ) -> Result<(), SandboxModelError> {
        self.validate_lineage(worktree)?;
        new_agent_admitted(
            assignment(worktree),
            NewAgent {
                id: self.id.as_str(),
                status: self.status,
                revision: self.revision,
                creation_key: &self.creation_key,
                creation_fingerprint: &self.creation_fingerprint,
                can_converse: self.capabilities.supports(RuntimeCapability::Conversation),
                last_seq: self.conversation.last_seq,
                guidance_revision: self.conversation.managed_guidance_revision,
                next_fence: self.work.next_fence,
            },
            &self.origin,
            self.runtime_effect_observation(),
            EarlierRecords {
                failure: self.failure.is_some(),
                turn_timeout: self.conversation.turn_timeout.is_some(),
                settings: self.conversation.settings.is_some(),
                preferences: !self.creation_preferences_match(clean_title),
                observations: !self.conversation.observations.is_empty(),
                worktree_recoveries: !self.work.worktree_recoveries.is_empty(),
            },
        )?;
        if let Some(first_message) = self.conversation.first_message.as_ref() {
            first_message.validate()?;
        }
        Ok(())
    }

    // formal: core — Recompute the original owner title and compare the exact retained pair. | agent_creation_title::creation_title
    fn creation_preferences_match(
        &self,
        clean_title: impl FnOnce(&str) -> Option<String>,
    ) -> bool {
        let preferences = &self.conversation.preferences;
        if preferences.is_empty() {
            return true;
        }
        let Some(title) = preferences.title.as_deref() else {
            return false;
        };
        let cleaned = clean_title(title);
        let valid = crate::agent_preference_record::valid_title(title);
        let selected = crate::agent_creation_title::creation_title(
            title,
            cleaned.as_deref(),
            valid,
            matches!(&self.origin, AgentOrigin::Manual | AgentOrigin::Lifecycle { .. }),
            preferences.revision,
        );
        selected.is_some_and(|(clean, owner)| {
            owner == Some(title) && self.title.as_deref() == Some(clean)
        })
    }

    // formal: core — Check the lineage, then the assigned Worktree and the counters, then the stored conversation. | agent::admission::startup_prerequisites
    pub fn validate_prerequisites(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        self.validate_lineage(worktree)?;
        startup_prerequisites(
            assignment(worktree),
            self.id.as_str(),
            self.revision,
            self.work.next_fence,
        )?;
        self.validate_conversation()
    }

    // formal: core — Ask the stored timeout whether it is valid, whether it names this Agent and whether it is open. | turn_timeout::state::timeout_state_valid
    fn timeout_check(&self) -> Option<TimeoutCheck> {
        let timeout = self.conversation.turn_timeout.as_ref()?;
        let valid = timeout.validate().is_ok();
        let same_incarnation = timeout.binding().matches_incarnation(self);
        Some(TimeoutCheck {
            valid,
            same_incarnation,
            open: timeout.is_open(),
        })
    }

    // formal: core — Check the recoveries, then the timeout, then the conversation with the result of each stored part. | agent::admission::stored_conversation
    pub fn validate_conversation(&self) -> Result<(), SandboxModelError> {
        self.validate_worktree_recoveries()?;
        retained_timeout(self.timeout_check())?;
        let conversation = &self.conversation;
        let operation = conversation.operation.as_ref();
        stored_conversation(
            RetainedConversation {
                status: self.status,
                previously_ready: self.ready_at.is_some(),
                conversation_id: conversation.conversation_id.as_deref(),
                runtime_generation: conversation.runtime_generation,
                active_turn: conversation.active_turn,
                last_seq: conversation.last_seq,
            },
            StoredParts {
                settings: conversation
                    .settings
                    .as_ref()
                    .map(|settings| settings.validate().is_ok()),
                preferences: conversation.preferences.validate().is_ok(),
                queued_messages: conversation
                    .queued_messages
                    .iter()
                    .all(|message| message.validate().is_ok()),
                first_message: conversation
                    .first_message
                    .as_ref()
                    .map(|record| record.validate().is_ok()),
                operation: operation.map(|record| record.validate().is_ok()),
                operation_sequence: operation.map(|record| record.sequence),
            },
            &conversation.queued_messages,
        )
    }

    // formal: core — Use the checked lifecycle plan before changing the Agent state. | agent_transition::plan_agent_transition
    pub fn transition(
        &mut self,
        next: AgentStatus,
        at: String,
        reason: Option<AgentStopReason>,
    ) -> Result<(), SandboxModelError> {
        use crate::agent_transition::{plan_agent_transition, AgentTransitionStamp, AgentTransitionState};

        let (status, revision, stamp) = plan_agent_transition(
            AgentTransitionState {
                status: self.status,
                requested_stop_reason: self.requested_stop_reason.as_ref(),
                conversation_id: self.conversation.conversation_id.as_deref(),
                runtime_generation: self.conversation.runtime_generation,
                ready_at: self.ready_at.as_deref(),
                revision: self.revision,
            },
            next,
            reason.as_ref(),
        )?;

        self.status = status;
        self.updated_at = at.clone();
        match stamp {
            AgentTransitionStamp::FirstReady => self.ready_at = Some(at),
            AgentTransitionStamp::Stopped => {
                self.requested_stop_reason = None;
                self.stop_reason = reason;
                self.stopped_at = Some(at);
            }
            AgentTransitionStamp::Deleted => self.deleted_at = Some(at),
            AgentTransitionStamp::Keep => {}
        }
        self.revision = revision;
        Ok(())
    }

    /// Persist stop intent and fence prior lifecycle authority without publishing `Stopped`.
    // formal: core — Admit the request, move the Agent to stopping and keep the reason. | agent::lifecycle::stop_request_admitted
    pub fn request_stop(
        &mut self,
        reason: AgentStopReason,
        at: String,
    ) -> Result<(), SandboxModelError> {
        stop_request_admitted(
            self.status,
            self.requested_stop_reason.as_ref(),
            self.stop_reason.as_ref(),
        )?;
        self.transition(AgentStatus::Stopping, at, None)?;
        self.requested_stop_reason = Some(reason);
        self.fail_pending_skill_for_stop();
        Ok(())
    }

    /// A stopping Agent can no longer confirm its unconfirmed live skill.
    // formal: core — Fail the last live skill when the rule says so. | agent::lifecycle::stop_fails_skill
    pub fn fail_pending_skill_for_stop(&mut self) {
        let Some(skill) = self.work.live_skills.last_mut() else {
            return;
        };
        if stop_fails_skill(self.status, Some(skill.status)) {
            skill.status = AgentSkillInstallStatus::Failed;
            skill.error = Some("agent_stopped_before_skill_confirmation".into());
        }
    }

    /// Schedule terminal cleanup without publishing `Deleted`.
    // formal: core — Move the Agent to deleting without a stop reason. | agent_transition::plan_agent_transition
    pub fn request_delete(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.transition(AgentStatus::Deleting, at, None)
    }

    // formal: core — Refuse invalid startup failure evidence before writing status, failure and time, then use the checked successor revision. | agent_transition::admit_agent_failure
    pub fn fail(&mut self, failure: TypedFailure, at: String) -> Result<(), SandboxModelError> {
        self.status =
            crate::agent_transition::admit_agent_failure(self.status, &failure.class, &failure.detail)?;
        self.failure = Some(failure);
        self.updated_at = at;
        self.revision = crate::agent_transition::next_agent_revision(self.revision)?;
        Ok(())
    }

    /// Select the process named by the admitted Open, including an uncertain Open
    /// that still needs cleanup. The initial incarnation keeps its legacy ID.
    // formal: core — Close the process of the one open operation, under the number that the operation carries. | agent::lifecycle::open_process_operation
    pub fn close_process_request(&self) -> Result<AgentCloseRequest, SandboxModelError> {
        let operation = open_process_operation(&self.work.receipts, &self.work.cleanup_debt)?;
        let incarnation = AgentProcessAction::Open
            .incarnation(self.id.as_str(), operation)
            .ok_or_else(|| SandboxModelError::invalid_value("agent.work.open_process"))?;
        Ok(AgentCloseRequest::new(
            AgentProcessAction::Close.operation_id(self.id.as_str(), incarnation),
            AgentSlot::new(self.id.as_str()),
        ))
    }

    // formal: core — Compare the four names of the Agent with those of the Worktree. | agent::admission::matching_lineage
    fn validate_lineage(&self, worktree: &Worktree) -> Result<(), SandboxModelError> {
        matching_lineage(
            RecordLineage {
                worktree: self.worktree_id.as_str(),
                workspace: self.workspace_id.as_str(),
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
            },
            RecordLineage {
                worktree: worktree.id.as_str(),
                workspace: worktree.workspace_id.as_str(),
                sandbox: worktree.sandbox_id.as_str(),
                owner: worktree.owner.as_str(),
            },
        )
    }
}

// formal: no decision — Borrow the state, the assigned Agent and the base commit of the Worktree.
fn assignment(worktree: &Worktree) -> WorktreeAssignment<'_> {
    WorktreeAssignment {
        status: worktree.status,
        agent: worktree.agent_id.as_ref().map(AgentId::as_str),
        base_commit: &worktree.base_commit,
    }
}

impl Agent {
    // formal: core — Name the model of the settings in force, or none. | agent::selection::named_model
    pub fn selected_model(&self) -> Option<String> {
        named_model(self.settings_in_force().model).map(str::to_owned)
    }

    // formal: core — Copy the settings in force into an owned record. | agent::selection::effective_settings
    pub fn settings(&self) -> AgentSettings {
        let settings = self.settings_in_force();
        AgentSettings {
            model: settings.model.to_owned(),
            reasoning_effort: settings.reasoning_effort,
            permission_mode: settings.permission_mode,
            system_prompt: settings.system_prompt.map(str::to_owned),
        }
    }

    /// Legacy profiles may defer model choice to the runtime. An empty model
    /// accurately represents that state; updates always name an exact model.
    // formal: core — Pass the saved settings and the profile defaults. | agent::selection::effective_settings
    fn settings_in_force(&self) -> SettingsView<'_> {
        let saved = self
            .conversation
            .settings
            .as_ref()
            .map(|settings| SettingsView {
                model: &settings.model,
                reasoning_effort: settings.reasoning_effort,
                permission_mode: settings.permission_mode,
                system_prompt: settings.system_prompt.as_deref(),
            });
        let profile = &self.profile.content;
        effective_settings(
            saved,
            ProfileDefaults {
                model: profile.model.as_deref(),
                reasoning_effort: profile.thinking_effort,
                permission_mode: profile.permission_level,
            },
        )
    }

    // formal: core — Ask the rule about the stored operation. | agent::selection::settings_await_replay
    pub fn settings_pending(&self) -> bool {
        match self.conversation.operation.as_ref() {
            Some(op) => settings_await_replay(op.intent.kind(), op.state),
            None => false,
        }
    }
}

impl Agent {
    // formal: core — Pass the saved prompt and the prompt of the profile. | agent::selection::effective_prompt
    pub fn system_prompt(&self) -> &str {
        let saved = self
            .conversation
            .settings
            .as_ref()
            .and_then(|settings| settings.system_prompt.as_deref());
        effective_prompt(saved, &self.profile.content.system_prompt)
    }
}

impl Agent {
    // formal: core — Return the stored operation when the rule says that its context is due. | agent::selection::context_awaits_replay
    pub fn managed_context_for_replay(&self) -> Option<&AgentOperationRecord> {
        let operation = self.conversation.operation.as_ref()?;
        if context_awaits_replay(operation.intent.kind(), operation.state) {
            Some(operation)
        } else {
            None
        }
    }
}

impl Agent {
    /// Every runtime mutation records debt before dispatch. Absence of both debt
    /// and receipts on this lifecycle reservation proves there is nothing to remove.
    // formal: core — Project presence from each original field and pass the exact origin. | agent_transition::no_agent_runtime_effects
    pub fn has_no_runtime_effects(&self) -> bool {
        crate::agent_transition::no_agent_runtime_effects(&self.origin, self.runtime_effect_observation())
    }

    // formal: no decision — Read presence from each retained runtime field.
    pub(crate) fn runtime_effect_observation(&self) -> crate::agent_transition::AgentRuntimeEffects {
        crate::agent_transition::AgentRuntimeEffects {
            work_receipts: !self.work.receipts.is_empty(),
            cleanup_debt: !self.work.cleanup_debt.is_empty(),
            resolved_skills: self.work.resolved_skills.is_some(),
            warm_conversation_id: self.work.warm_conversation_id.is_some(),
            live_skills: !self.work.live_skills.is_empty(),
            conversation_id: self.conversation.conversation_id.is_some(),
            runtime_generation: self.conversation.runtime_generation.is_some(),
            active_turn: self.conversation.active_turn.is_some(),
            operation: self.conversation.operation.is_some(),
            queued_messages: !self.conversation.queued_messages.is_empty(),
            ready_at: self.ready_at.is_some(),
        }
    }
}

impl TurnTimeoutAgent for Agent {
    // formal: no decision — Borrow the identity, turn and status fields of this Agent.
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
    // formal: core — Pass what the stored timeout says about itself. | agent::admission::timeout_blocks_purge
    pub fn blocks_retired_sandbox_purge(&self) -> bool {
        timeout_blocks_purge(self.timeout_check())
    }
}
