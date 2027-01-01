//! The Sandbox -> Workspace -> Worktree -> Agent domain hierarchy.
mod desktop;
mod runtime_migration_guard;
pub use desktop::{
    has_desktop, DesktopAdmission, DesktopAuthorization, DesktopConnection, DesktopError,
    DesktopFrame, DesktopService, RetainedRuntimeHydrator,
};
pub use runtime_migration_guard::{
    runtime_desktop_activity_snapshot, runtime_desktop_process_incarnation,
    try_acquire_runtime_migration_guard, RuntimeDesktopActivitySnapshot, RuntimeMigrationBusy,
    RuntimeMigrationGuard,
};
mod admin;
mod auto_pause_operator;
pub use auto_pause_operator::{
    AutoPauseBatch, AutoPauseSandboxRefusal, SandboxAutoPauseService, AUTO_PAUSE_BATCH_LIMIT,
    AUTO_PAUSE_MAX_BATCH,
};
use cma_sandbox_domain::agent;
pub mod agent_access;
pub mod agent_access_catalog;
pub mod agent_access_tool;
pub mod agent_artifacts;
pub mod agent_attachments;
pub mod agent_browser_control;
pub mod agent_capacity_recovery;
mod agent_context;
pub mod agent_environment;
pub mod agent_filesystem;
pub mod agent_io;
pub mod agent_live_skills;
mod agent_managed_context;
mod agent_operation {
    pub use cma_sandbox_domain::agent_operation::{
        AgentApprovalDecision, AgentOperationDelivery, AgentOperationFailure, AgentOperationIntent,
        AgentOperationKind, AgentOperationRecord,
    };
}
pub mod agent_output_index {
    #[cfg(test)]
    use super::{AgentLogEntry, AgentLogKind};
    #[cfg(test)]
    use crate::AgentId;

    pub use cma_conversation_domain::agent_output_index::{
        AgentOutputChange, AgentOutputDelta, AgentOutputTool, AgentOutputTotals,
        AgentTextOutputTotals, AgentToolOutputState, AgentTurnOutputIndex,
    };

    pub use cma_conversation_domain::agent_output_index::recorded_output_call;

    #[cfg(test)]
    mod tests;
}
mod agent_preferences;
mod agent_settings;
pub mod desktop_creation;
pub mod prompt_start_rules;
use cma_sandbox_domain::retained_operation_recovery;
pub mod task_acceptance;
#[cfg(test)]
mod task_acceptance_tests;
pub use cma_sandbox_domain::task_experience;
pub mod task_template;
pub use agent_preferences::{AgentInstructionPolicy, AgentPreferences, AgentPreferencesUpdate};
mod agent_settings_authority;
pub use agent_live_skills::{AgentSkillInstallStatus, AgentSkillInstallation};
pub use agent_settings_authority::{AgentSettingsAuthorization, AgentSettingsFence};
mod agent_settings_recovery;
mod agent_settings_validation;
pub use agent_settings::AgentSettings;
mod admission;
mod admission_checkpoint;
mod agent_failure_projection;
pub mod agent_observation;
mod agent_operation_dispatch;
mod agent_operation_queue;
mod agent_operation_service;
mod agent_operation_settlement;
mod agent_read_types;
mod agent_reply_preview;
pub use agent_failure_projection::{public_agent_turn_failure, sanitize_agent_transcript};
pub use agent_reply_preview::{normalize_reply_preview, AgentReplyPreview, AssistantReplyPreview};
pub mod agent_event_read_diagnostics;
mod agent_reads;
pub use admission_checkpoint::AgentLogCheckpoint;
mod agent_log_projection;
mod agent_reads_fold;
mod agent_reads_transcript;
mod agent_reads_usage;
mod agent_transcript_window;
pub use agent_log_projection::{
    AgentLogAnswerEvidence, AgentLogAnswerLookup, AgentLogEvidenceChange, AgentLogProjectionState,
    AgentLogQueuedReference, AgentLogTurnFacts, AgentLogTurnLookup, BoundedAgentLogFold,
};
pub use agent_reads_transcript::{
    AgentTranscriptFold, AgentTranscriptPage, AgentTranscriptPageRequest,
};
pub use agent_transcript_window::AgentTranscriptWindow;
mod agent_runtime;
mod agent_service;
use cma_sandbox_domain::{agent_skill_records, agent_work, worktree_recovery_records};
mod agent_worktree_recovery;
pub mod answer_deliverables;
pub use agent_service::{AgentRestartControl, AgentRestartObservation, AgentRestartService};
pub use cma_sandbox_domain::work_retry;
pub use agent_worktree_recovery::{
    plan_agent_worktree_recovery, worktree_add_cleanup_debt, AgentWorktreeRecovery,
    AgentWorktreeRecoveryContext, AgentWorktreeRecoveryMutation,
};
mod background_checkpoint;
pub mod binding;
pub mod channel_usage;
mod checkpoint_cadence;
mod checkpoint_capture;
pub mod colors;
pub mod control;
mod conversation;
mod conversation_fold;
mod conversation_observation;
mod conversation_observation_fold;
pub mod ingress_ownership;
pub mod message_feedback;
pub mod provider_associations;
pub mod suggestions;
pub use conversation_observation::{
    AgentDescriptionSource, AgentObservations, AgentRuntimeMetadata, AgentTurnUsage,
    AgentUsageCheckpoint,
};
pub mod agent_ledger_recovery;
mod conversation_fold_support;
mod conversation_record_observation;
mod conversation_recorder;
pub use conversation_record_observation::{observe_agent_output, AgentOutputCategory};
pub mod ledger_census;
pub use cma_sandbox_domain::sandbox::ledger_collection_artifact;
pub mod ledger_maintenance;
mod lifecycle_bootstrap {
    use super::{Agent, Sandbox, Workspace};

    pub(super) use cma_sandbox_domain::sandbox::lifecycle_bootstrap::bootstrap_workspace;

    pub trait AgentBootstrapPolicy {
        fn bootstrap_operation<'a>(&'a self, parent: &Sandbox) -> Option<&'a str>;
        fn bootstrap_lineage<'a>(&'a self, parent: &Sandbox, workspace: &Workspace) -> Option<&'a str>;
        fn prepared_creation_lineage<'a>(
            &'a self,
            parent: &Sandbox,
            workspace: &Workspace,
        ) -> Option<&'a str>;
    }

    impl AgentBootstrapPolicy for Agent {
        fn bootstrap_operation<'a>(&'a self, parent: &Sandbox) -> Option<&'a str> {
            self.lifecycle_bootstrap_operation(parent)
        }

        fn bootstrap_lineage<'a>(&'a self, parent: &Sandbox, workspace: &Workspace) -> Option<&'a str> {
            self.lifecycle_bootstrap_lineage(parent, workspace)
        }

        fn prepared_creation_lineage<'a>(
            &'a self,
            parent: &Sandbox,
            workspace: &Workspace,
        ) -> Option<&'a str> {
            self.prepared_lifecycle_creation_lineage(parent, workspace)
        }
    }

    #[cfg(test)]
    mod tests;
}
mod provenance;
mod provenance_inventory;
mod provenance_service;
pub mod retirement_archive;
pub mod reviewed_retirement;
pub use provenance::{
    AgentCreationCategory, AgentCreationOrigin, AgentCreationProvenance, AgentCreationProvenanceExt,
};
pub use provenance_inventory::{
    AgentProvenanceInventoryQuery, AgentProvenanceInventoryRow, AgentProvenanceInventoryService,
};
pub use provenance_service::{
    AgentProvenanceDetails, AgentProvenanceReading, AgentProvenanceService,
};
mod binding_creation;
use cma_sandbox_domain::credential;
mod credential_prerequisite;
pub use cma_sandbox_domain::SandboxModelError;
mod event {
    pub use cma_sandbox_domain::agent_log_records::*;
    pub use cma_sandbox_domain::sandbox_event::*;
}
pub use cma_sandbox_domain::failed_provision_record::SandboxFailedRuntimeProvision;
mod first_message_dispatch;
mod first_message_service;
mod hierarchy;
pub mod home_backup;
pub use cma_sandbox_domain::key_expiry::{
    key_expired_for_retirement, retirement_expiry_ceiling_ms,
};
pub use cma_sandbox_domain::retirement_expiry_evidence;
pub mod task_activity;
mod task_status;
pub type SandboxNativePool = cma_sandbox_domain::home_native::SandboxNativePool<
    layer3_adapter::agent_sandbox::NativePoolClaimRequest,
>;
mod home_recovery;
mod home_restore;
pub use home_restore::{
    SandboxHomeRestore, SandboxHomeRestoreAttestation, SandboxHomeRestoreEvidence,
    SandboxHomeRestoreEvidenceKind, SandboxHomeRestoreReceipt, SandboxSupersededHome,
};
mod idle_evidence;
mod inactivity;
pub use idle_evidence::{agentless_idle_refusal, agentless_idle_with_children};
mod launch_recovery;
mod launch_service;
pub mod lifecycle {
    pub use cma_sandbox_domain::lifecycle::*;
    pub use cma_sandbox_domain::lifecycle::classify_request as admit;
}
mod lifecycle_metadata;
mod lifecycle_result;
pub use lifecycle_result::{
    runtime_update_parked, SandboxLifecycleAction, SandboxLifecycleAdmission,
    SandboxLifecycleResult, SandboxLifecycleResultState, LIFECYCLE_RESULT_SECONDS,
};
use cma_sandbox_domain::sandbox::lifecycle_execution_support;
mod lifecycle_service;
mod limits;
mod pending_approvals;
use cma_sandbox_domain::provision;
mod queued_message;
mod restored_connection;
mod retained_admission;
mod retained_recovery;
mod retained_reopen;
mod retained_reopen_service;
#[cfg(test)]
mod retained_reopen_tests;
mod retained_suspended_reopen;
pub mod turn_timeout {
    //! Compatibility paths for retained turn timeout records and transactions.
    mod publication;
    mod settlement;

    pub use cma_sandbox_domain::turn_timeout::*;
    pub use publication::validate_ordinary_publication;
    pub use settlement::TurnTimeoutSettlement;
}
pub use retained_reopen::{
    apply_retained_reopen, RetainedReopenAccepted, RetainedReopenHistory, RetainedReopenProof,
    RetainedReopenReceipt, RetainedReopenReplay, RetainedReopenRequest, RetainedReopenSnapshot,
    RetainedReopenVerifier,
};
pub use retained_reopen_service::{RetainedReopenError, RetainedReopenPath, RetainedReopenService};
pub use retained_suspended_reopen::{
    apply_suspended_reopen, RetainedSuspendedReopenProof, RetainedSuspendedReopenReceipt,
    RetainedSuspendedReopenRequest,
};
pub use cma_sandbox_domain::revive::{SandboxReviveCause, SandboxReviveFailureClass};
mod rotate;
pub use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
mod runtime_health;
pub use retained_recovery::{
    RetainedRecoveryAssessment, RetainedRecoveryDisposition, RetainedRecoveryError,
    RetainedRecoveryInspector, RetainedRecoveryService, RetainedRecoverySnapshot,
    RetainedRecoverySource,
};
mod runtime_migration;
pub use runtime_migration::*;
mod custom_runtime;
pub use custom_runtime::{
    SandboxCustomRuntimeMigration, SandboxCustomRuntimeOrigin, SandboxCustomRuntimeState,
};
mod retained_runtime_transition;
pub use retained_runtime_transition::{
    next_replacement_runtime_generation, RetainedRuntimePolicyBinding, RetainedRuntimeTransition,
    RetainedRuntimeTransitionRequest,
};
pub use cma_sandbox_domain::retained_runtime_migration::SandboxRuntimeImageOrigin;
mod runtime_update;
pub use runtime_update::{
    runtime_update_agents_are_idle, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState,
};
mod runtime_update_service;
pub use runtime_update_service::{SandboxRuntimeUpdateError, SandboxRuntimeUpdateService};
mod runtime_recovery_agents;
mod unpublished_recovery;
mod unpublished_recovery_legacy;
mod unpublished_recovery_reservation;
pub use cma_sandbox_domain::unpublished_recovery_records::{
    SandboxUnpublishedRecoveryQuiescence, SandboxUnpublishedRecoveryState,
};
pub use unpublished_recovery::{
    apply_unpublished_runtime_recovery, SandboxRecoveryConversationProof,
    SandboxUnpublishedRecoveryMutation, SandboxUnpublishedRecoveryProof,
    SandboxUnpublishedRecoveryRequest, SandboxUnpublishedRecoverySnapshot,
    SandboxUnpublishedRecoveryVerifier,
};
mod capacity;
#[allow(clippy::module_inception)]
mod sandbox;
pub use capacity::{OwnerSandboxCapacity, SandboxCapacitySnapshot, SandboxQuotaUsage};
mod service;
mod service_access_service;
#[cfg(test)]
mod service_access_tests;
mod service_creation;
#[cfg(test)]
mod service_scope_tests;
mod service_trust;
pub use cma_sandbox_domain::status::{
    AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus,
};
pub mod store;
mod title;
mod title_sanitize;
mod title_effect;
mod title_service;
pub use title_effect::{
    AgentTitleEffect, AgentTitleEffectIntent, AgentTitleEffectState, PreparedAgentTitle,
};
mod title_store;
mod warmup;
use cma_sandbox_domain::workspace;
mod workspace_scheduling;
#[doc(hidden)]
use cma_sandbox_domain::workspace_prepare_observations;
use cma_sandbox_domain::workspace_prepare_recovery;
mod workspace_prepare_recovery_policy;
mod workspace_service;
pub use workspace_prepare_observations::{
    WorkspacePrepareObservation, WorkspacePrepareObservations,
};
pub use workspace_prepare_recovery::{
    WorkspacePrepareRecovery, WorkspacePrepareRecoveryAttempt, WorkspacePrepareRecoveryCompletion,
};
pub use admin::{
    AgentAdminSummary, OperatorError, SandboxAdminQuery, SandboxAdminStore, SandboxAdminSummary,
    SandboxAdminView, SandboxOperatorService, SandboxOverview, SandboxRetirement,
    SandboxRetirementResult, StoredSandboxRetirement, WorkspaceAdminSummary,
};
pub use agent::{Agent, AgentOrigin, AgentStopReason, ConversationState};
pub use lifecycle_bootstrap::AgentBootstrapPolicy;
pub use agent_context::{
    AgentContextDefaults, AgentContextError, AgentContextOverrides, AgentContextService,
    AGENT_CONTEXT_ADMISSION_BOUND,
};
pub use agent_operation::{
    AgentApprovalDecision, AgentOperationDelivery, AgentOperationFailure, AgentOperationIntent,
    AgentOperationKind, AgentOperationRecord,
};
pub use agent_operation_service::{
    AgentMessageOutcome, AgentOperationError, AgentOperationReceipt, AgentOperationService,
    AgentOperationStore,
};
pub use agent_read_types::{
    AgentLineage, AgentListQuery, AgentReadError, AgentResourceReading, AgentTranscript,
    AgentTranscriptMessage, AgentTranscriptRole, AgentTranscriptTurn, AgentTurnOutcome, AgentUsage,
    AgentUsageReading, SandboxResourceReadError, SandboxResourceReader, SandboxResourceReading,
};
pub use agent_reads::{
    privacy_export, AgentBufferedEventRequest, AgentConfigurationRead, AgentDetailReading,
    AgentEventStreamAuthorization, AgentEventStreamHeader, AgentEventStreamSnapshot,
    AgentHistoryCursor, AgentHistoryReading, AgentInventoryItem, AgentOriginalRequest,
    AgentOutputObservation, AgentReadService, AgentReplayEntry, AgentReplayWindow,
    AgentResponseBinding, AgentResponseObservation, AgentResponseObservationError,
    AgentRetainedOutput, AgentRetainedOutputAvailability, AgentRetainedOutputPage,
    AgentSourceReadError, AgentSourceReading, AgentVisibleLogEntry, RetainedChoiceWarning,
    SharedAgentDetail, SharedAgentOrigin, RETAINED_OUTPUT_CHUNK_BYTES,
};
pub use agent_runtime::{
    AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeInput, AgentRuntimeInputError,
    AgentRuntimeInputSender, AgentRuntimePromptResponse, AgentRuntimeRegistry, AgentRuntimeTarget,
    AgentRuntimeTurnStopReason, AgentRuntimeUpdate,
};
pub use agent_service::{AgentService, AgentServiceError, CreateAgent};
pub use agent_work::{
    AgentCleanupDebt, AgentEffect, AgentWorkLease, AgentWorkReceipt, AgentWorkState,
    ResolvedAgentSkill,
};
pub use background_checkpoint::{
    SandboxBackgroundCheckpoint, SandboxBackgroundCheckpointPlan,
    SandboxBackgroundCheckpointProgress,
};
pub use checkpoint_cadence::{
    sandbox_checkpoint_due, sandbox_checkpoint_due_with_interval, SandboxCheckpointConversation,
    SandboxCheckpointConversationRef, SandboxCheckpointHistory, SandboxCheckpointPublication,
    SandboxCheckpointRef, MAX_SANDBOX_CONVERSATION_SNAPSHOT_BYTES,
    SANDBOX_CHECKPOINT_INTERVAL_SECONDS,
};
pub use checkpoint_capture::{SandboxCheckpointCapture, SandboxCheckpointCapturePhase};
pub use conversation_fold::AgentOutputCapture;
pub use conversation::{
    AgentConversationError, AgentMessageAssembly, AgentOutputCommit, AgentUpdateOutcome,
    AgentUpdateOutcomeExt, AgentUpdateRecorder, MAX_DURABLE_AGENT_MESSAGE_BYTES,
};
pub use conversation_recorder::{
    AgentHeadSubscription, AgentLiveDelivery, AgentLiveError, AgentLiveEvent, AgentLiveFragment,
    AgentLiveFragmentKind, AgentLiveInterruption, AgentLivePublisher, AgentLiveSource,
    AgentLiveSubscription, AgentOutputCoalescePolicy, DurableAgentUpdateRecorder,
};
pub use credential::{
    InitialServiceConnection, RepositoryCredentialRequirement, SandboxCredentialAuthority,
    SandboxCredentialSource, SandboxCredentialState, SandboxRevokeDebt, SandboxServiceGrant,
    SandboxServiceScopeRevision, SandboxSignInState, ServiceConnectionSelection,
};
pub use credential_prerequisite::{
    FixedSandboxCredentialPrerequisite, SandboxCredentialPrerequisite,
    SandboxCredentialPrerequisiteError,
};
pub use event::{
    AgentAvailableCommand, AgentConfigOption, AgentLogEntry, AgentLogKind, AgentPlanStep,
    AgentPreparationStage, ExternalApprovalResolution, RecordedToolOutput, SandboxEvent,
    SandboxEventKind,
};
pub use cma_sandbox_domain::first_message::{
    FirstMessageDelivery, FirstMessageFailure, FirstMessagePreparation, FirstMessagePurpose,
    FirstMessageRecord, MAX_FIRST_MESSAGE_BYTES,
};
pub use first_message_service::{AgentWorkAuthority, FirstMessageDispatchOutcome};
pub use hierarchy::{
    AgentHierarchySummary, HierarchyCounts, HierarchyReadError, HierarchyReadService,
    HierarchyReadStore, OwnerSandboxQuery, SandboxAgentLineage, SandboxDetailPhase,
    SandboxDetailRecord, SandboxDetailTimer, SandboxHierarchyReading, SandboxHierarchyRecord,
    SandboxHierarchySummary, SandboxHierarchyView, SandboxInventoryReading, SandboxInventoryRecord,
    SandboxSnapshotDownload, SandboxSummaryLineageRecord, SandboxWorkspaceLineage,
    SandboxWorktreeLineage, SharedHierarchyAgent, SharedSandboxHierarchy, SharedSandboxSummary,
    SharedWorkspaceHierarchy, SharedWorkspaceSummary, SharedWorktreeSummary,
    WorkspaceHierarchyReading, WorkspaceHierarchyRecord, WorkspaceHierarchySummary,
    WorkspaceHierarchyView, WorktreeHierarchyReading, WorktreeHierarchySummary,
};
pub type SandboxHome = cma_sandbox_domain::home::SandboxHome<
    layer3_adapter::agent_sandbox::NativePoolClaimRequest,
>;
pub use home_recovery::{SandboxHomeRecovery, SandboxRecoveryPause};
pub use inactivity::{
    has_open_desktop_session, inactivity_pause_notice, is_inactivity_pause_candidate,
    is_platform_stop_pause_candidate, is_quiet_pause_candidate, register_open_desktop_session,
    unregister_open_desktop_session, InactivityPauseRefusal, SandboxAgentActivity,
    SandboxAgentLogActivity, PLATFORM_SPEND_PAUSE_NOTICE,
};
pub use cma_sandbox_domain::interruption::{SandboxInterruption, SandboxInterruptionCause};
pub use lifecycle_metadata::SandboxLifecycleMetadata;
pub use lifecycle_service::SandboxLifecycleCommandError;
pub use limits::{enforce_agent_limit, enforce_workspace_limit, SandboxLimitError};
pub use queued_message::{
    QueuedAgentMessage, QueuedMessageState, MAX_AGENT_MESSAGE_BYTES, MAX_QUEUED_AGENT_MESSAGES,
    QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS,
};
pub use rotate::{
    image_rotation_required, SandboxRotationAccounting, SandboxRotationAccountingOutcome,
    SandboxRotationAgentIdentity, SandboxRotationIdentity,
};
pub use sandbox::{RuntimeBinding, Sandbox, SandboxLifecycleBlocker, SandboxLimits, TypedFailure};
pub use service::{
    CreateSandbox, SandboxOrigin, SandboxPolicy, SandboxPolicySource, SandboxService,
    SandboxServiceError,
};
pub(crate) use service_trust::foreign_workspace_setups;
pub use store::{
    InMemorySandboxStore, Page, PageRequest, SandboxImageRotationRequest,
    SandboxInactivityPauseRequest, SandboxLaunchCommandDisposition, SandboxLaunchCommandOutcome,
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandOutcome, SandboxMaintenanceOutcome,
    SandboxMaintenanceStore, SandboxStoreError,
};
pub use title::{
    AgentTitle, AgentTitleError, AgentTitleGenerationContext, AgentTitleGenerationError,
    AgentTitleGenerationRequest, AgentTitleGenerationResponse, AgentTitleGenerator,
    AgentTitleSource, AgentTitleTranscript, AGENT_TITLE_ATTEMPTS, AGENT_TITLE_CALL_TIMEOUT_SECONDS,
    AGENT_TITLE_CLAIM_SECONDS, AGENT_TITLE_FALLBACK_SCALARS, AGENT_TITLE_INPUT_BYTES,
    AGENT_TITLE_MAX_ATTEMPTS, AGENT_TITLE_MAX_SCALARS, AGENT_TITLE_RETRY_SECONDS,
    AGENT_TITLE_SYSTEM_PROMPT, EMPTY_AGENT_TITLE_FALLBACK,
};
pub use title_service::{AgentTitleOutcome, AgentTitleService, AgentTitleServiceError};
pub use title_store::{
    AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest, AgentTitleStore,
    AgentTitleStoreError, InMemoryAgentTitleStore, SetAgentTitleOutcome, StoredAgentTitle,
};
pub use warmup::{
    WarmAgent, WarmSandbox, WarmSandboxPlan, WarmSandboxState, WarmWorkspace, WarmWorkspacePlan,
};
pub use workspace::{Workspace, WorkspaceOrigin, WorkspaceSource};
pub use workspace_scheduling::WorkspaceScheduling;
pub use workspace_prepare_recovery_policy::WorkspaceRecoveryPolicy;
pub use workspace_service::{
    CreateInlineWorkspace, CreateWorkspace, InlineWorkspaceSource, WorkspaceService,
    WorkspaceServiceError,
};
pub use cma_sandbox_domain::workspace_work::{WorkspaceWorkLease, WorkspaceWorkState};
pub use cma_sandbox_domain::worktree::Worktree;
pub use cma_sandbox_domain::execution::ProvisioningExecution;
pub use pending_approvals::PendingAgentApprovals;
pub use provision::{
    RetirementAuthorityVersion, RetirementCredentialRecovery, SandboxWorkLease, SandboxWorkState,
};
#[cfg(test)]
mod agent_model_tests;
#[cfg(test)]
mod agent_operation_tests;
#[cfg(test)]
mod agent_reads_tests;
#[cfg(test)]
mod agent_service_tests;
#[cfg(test)]
mod always_on_tests;
#[cfg(test)]
mod checkpoint_tests;
#[cfg(test)]
mod checkpoint_export_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod command_test_support;
#[cfg(test)]
mod hierarchy_tests;
#[cfg(test)]
mod inactivity_tests;
#[cfg(test)]
mod launch_service_tests;
#[cfg(test)]
mod lifecycle_eligibility_tests;
#[cfg(test)]
mod lifecycle_execution_tests;
#[cfg(test)]
mod lifecycle_service_tests;
#[cfg(test)]
pub(crate) mod lifecycle_test_support;
#[cfg(test)]
mod home_compatibility_tests;
#[cfg(test)]
mod lifecycle_aggregate_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod revive_tests;
#[cfg(test)]
mod rotate_tests;
mod runtime_capacity;
#[cfg(test)]
mod runtime_generation_tests;
#[cfg(test)]
mod runtime_update_lifecycle_tests;
#[cfg(test)]
mod runtime_update_parked_tests;
#[cfg(test)]
mod runtime_update_resume_tests;
#[cfg(test)]
mod runtime_update_settled_rollback_tests;
#[cfg(test)]
mod runtime_update_test_support;
#[cfg(test)]
mod runtime_update_tests;
#[cfg(test)]
#[path = "../sandbox_usage_tests.rs"]
mod sandbox_usage_tests;
#[cfg(test)]
mod service_tests;
mod suspended_runtime;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod title_effect_tests;
#[cfg(test)]
mod title_service_tests;
#[cfg(test)]
mod title_store_edge_tests;
#[cfg(test)]
mod title_store_tests;
#[cfg(test)]
mod title_value_tests;
#[cfg(test)]
mod workspace_service_tests;
pub use {runtime_capacity::RuntimeCapacityError, task_status::AgentTaskStatus};
pub mod model_credit;

/// The accepted subscription command, for attribution to its caller. Never stored or serialized.
#[derive(Clone, Copy, Debug)]
pub enum SubscriptionDecision {
    Start,
    Reconnect,
    Cancel,
    Launch,
}
