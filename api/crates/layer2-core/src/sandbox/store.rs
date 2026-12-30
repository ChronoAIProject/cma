use crate::ids::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use async_trait::async_trait;
pub use cma_sandbox_domain::store::SandboxStoreError;
pub use cma_sandbox_domain::store::SandboxEventStore;

use super::{
    Agent, AgentLogEntry, AgentLogKind, Sandbox, SandboxEvent, SandboxEventKind, SandboxStatus,
    Workspace, Worktree,
};

mod sandbox;
pub use sandbox::SandboxStore;
pub mod ledger_collection;
mod service_traits;
pub use super::binding::BindingStore;
use cma_sandbox_domain::store::page;
pub use service_traits::*;

mod agent;
pub use agent::AgentStore;
mod agent_log;
pub use agent_log::{breaks_answer_turn, AgentLogFinalAnswer, AgentLogStore};
#[cfg(any(test, feature = "test-support"))]
pub mod agent_log_contract;
mod agent_response_log;
pub use agent_response_log::{
    indexed, AgentResponseCapture, AgentResponseLogStore, AgentResponseLogWindow,
};
mod agent_log_publication;
pub use agent_log_publication::AgentLogPublicationIdentity;
mod sandbox_worker;
pub use sandbox_worker::SandboxWorkerStore;
mod work_authority;
use cma_sandbox_domain::store::work_lease;
mod work_snapshot;
pub use work_authority::{ClaimedWork, WorkAuthority, WorkAuthorityFailure};
pub use work_lease::{
    WorkAuthorityProtocol, WorkLeaseGrant, WORK_LEASE_SECONDS, WORK_RENEW_SECONDS,
};
pub use work_snapshot::{sandbox_content_matches, workspace_content_matches};
mod workspace_worker;
pub use workspace_worker::{
    WorkspacePreparationCompletion, WorkspaceWorkerPolicy, WorkspaceWorkerStore,
};

mod agent_control;
mod agent_restart;
pub use agent_restart::{
    AgentRestartAcceptance, AgentRestartDispatch, AgentRestartRequest, AgentRestartSource,
    AgentRestartTeardown, AgentRestartTeardownProof, AgentRestartTeardownPublication,
    AgentRestartWork, AgentRuntimeLineage, AgentStopReceipt,
};
mod background_checkpoint;
pub use agent_control::{
    AgentControlResult, AgentControlStore, AgentControlStoreError, AgentControlTarget,
    AgentDeleteRequest, AgentStopRequest,
};
mod agent_reads;
pub use agent_reads::{AgentReadQueryStore, AgentRetainedOutputCapture};
mod reconciliation;
pub use reconciliation::{
    apply_sandbox_runtime_loss, is_native_retirement_sandbox, precheck_runtime_loss_agents,
    precheck_sandbox_runtime_loss, retirement_debt_is_local, validate_sandbox_runtime_loss_request,
    ReconciliationHomeReservation, ReconciliationSandbox, SandboxReconciliationStore,
    SandboxRuntimeLossAgentMutation, SandboxRuntimeLossApplication, SandboxRuntimeLossMutation,
    SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
};
mod channel_usage;
pub use channel_usage::{
    channel_usage_cursor, channel_usage_page, AgentChannelUsageSnapshot, AgentChannelUsageStore,
};
mod provenance;
mod provenance_inventory;
pub use provenance::{
    AgentProvenanceBackfillStore, AgentProvenanceSnapshot, AgentProvenanceStore,
    ProvenanceBackfillOutcome, ProvenanceBackfillProgress,
};
pub use provenance_inventory::{
    AgentProvenanceInventoryStore, AgentProvenanceOmission, PersonalAgentProvenanceScan,
};
mod agent_admission;
pub use agent_admission::{
    AgentAdmission, AgentAdmissionResult, AgentAdmissionStore, AgentCreation,
};
mod agent_conversation;
mod agent_conversation_capacity;
pub use agent_conversation_capacity::AgentConversationCapacitySettlement;
mod stale_turn_settlement;
pub use stale_turn_settlement::StaleTurnSettlement;
mod agent_message_checkpoint;
mod agent_reopen;
pub use agent_conversation::{
    validate_agent_conversation_admission, AgentConversationMutation, AgentConversationStore,
};
pub use agent_message_checkpoint::{AgentMessageCheckpoint, AgentMessageSnapshot};
pub use agent_reopen::{AgentReopenGuard, OwnerRestartOutputFence, ReopenRefusalFence};
mod agent_lifecycle;
mod agent_skill_result;
pub use agent_skill_result::{requires_agent_skill_result_guard, AgentSkillResultGuard};
mod agent_log_capacity;
pub use agent_log_capacity::{plan_agent_log_capacity_failure, AGENT_LOG_CAPACITY_FAILURE};
mod agent_repeated_failure;
pub use agent_repeated_failure::{
    plan_agent_repeated_failure, validate_agent_repeated_failure, AgentRepeatedFailure,
};
mod agent_cleanup_capacity;
pub use agent_cleanup_capacity::{
    agent_cleanup_capacity_retry, agent_cleanup_capacity_retry_hint,
    plan_agent_cleanup_capacity_retry, plan_agent_marked_cleanup_capacity_retry,
    plan_agent_runtime_ledger_hold_retry, plan_agent_runtime_startup_hold_retry,
    validate_agent_cleanup_capacity_log, validate_agent_cleanup_capacity_log_with_retry,
    AGENT_RUNTIME_LEDGER_HOLD, AGENT_RUNTIME_LEDGER_HOLD_DETAIL, AGENT_RUNTIME_STARTUP_HOLD,
    AGENT_RUNTIME_STARTUP_HOLD_DETAIL, NORMAL_AGENT_LOG_ENTRIES,
};
mod agent_sign_in;
pub use agent_lifecycle::{
    AgentConnectionRecoveryCandidate, AgentCreateAdmission, AgentRetryObservation,
    AgentStartupClaim, AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery,
    AgentWorkMutation, AgentWorkPublication, AgentWorkPublicationLineage,
    AgentWorkPublicationParents, AgentWorkerStore, PendingAgentWork, StartupWorkFilter,
    VersionedWorktree,
};
pub use agent_sign_in::apply_agent_sign_in;
mod agent_work_claim;
pub use agent_work_claim::{AgentWorkClaimDetail, AgentWorkClaimError};
pub use cma_sandbox_domain::sandbox::store::agent_restart_ready::owner_restart_ready;
mod agent_work_evidence_validation;
mod agent_work_prepared_open_ready;
pub use agent_work_prepared_open_ready::{
    validate_prepared_agent_open_ready, PreparedAgentOpenContext,
};
mod agent_work_identity;
mod agent_work_transition_validation;
mod agent_work_validation;
mod agent_worktree_validation;
mod missing_runtime_stop {
    use super::AgentRuntimeLineage;
    use crate::sandbox::{Agent, Sandbox};

    // formal: open — Prove delegation with the retained claim generation when the lower Stop rule is verified.
    pub fn missing_runtime_stop_is_eligible(agent: &Agent, sandbox: &Sandbox) -> bool {
        cma_sandbox_domain::store::missing_runtime_stop::missing_runtime_stop_is_eligible(
            agent,
            sandbox,
            |request| request.runtime_generation,
        )
    }

    // formal: open — Prove delegation with the retained claim generation when the lower restart rule is verified.
    pub fn missing_runtime_restart_teardown_is_eligible(
        agent: &Agent,
        sandbox: &Sandbox,
        source_runtime: &AgentRuntimeLineage,
    ) -> bool {
        cma_sandbox_domain::store::missing_runtime_stop::missing_runtime_restart_teardown_is_eligible(
            agent,
            sandbox,
            source_runtime,
            |request| request.runtime_generation,
        )
    }
}
#[cfg(test)]
mod missing_runtime_stop_tests;
mod retired_cleanup {
    use crate::sandbox::{Agent, Sandbox, Worktree};

    pub use cma_sandbox_domain::store::retired_cleanup::RetiredCleanupRefusal;

    // formal: open — Prove delegation of the concrete legacy snapshot after the lower eligibility rule is verified.
    pub fn retired_sandbox_cleanup_is_absent(agent: &Agent, sandbox: &Sandbox) -> bool {
        cma_sandbox_domain::store::retired_cleanup::retired_sandbox_cleanup_is_absent(agent, sandbox)
    }

    // formal: open — Prove delegation and the exact lower refusal once the retained cleanup rule is verified.
    pub fn validate_retired_initial_worktree_cleanup(
        agent: &Agent,
        worktree: &Worktree,
        sandbox: &Sandbox,
    ) -> Result<(), RetiredCleanupRefusal> {
        cma_sandbox_domain::store::retired_cleanup::validate_retired_initial_worktree_cleanup(
            agent, worktree, sandbox,
        )
    }
}
pub use agent_work_evidence_validation::{MAX_AGENT_CLEANUP_DEBT, MAX_AGENT_WORK_RECEIPTS};
pub use agent_work_validation::{
    missing_runtime_restart_teardown_is_eligible, missing_runtime_stop_is_eligible,
    retiring_sandbox_process_is_absent, validate_agent_work_mutation,
    validate_agent_work_mutation_with_sandbox, validate_agent_workspace_binding,
};
pub use retired_cleanup::{
    retired_sandbox_cleanup_is_absent, validate_retired_initial_worktree_cleanup,
    RetiredCleanupRefusal,
};
mod sandbox_admission;
pub use sandbox_admission::{
    allocated_sandbox_name, valid_admission_fingerprint, CreationFence, SandboxAdmission,
    SandboxAdmissionName, SandboxAdmissionReplay, SandboxAdmissionResult, SandboxAdmissionStore,
    SandboxLimitClass,
};
mod lifecycle_command;
pub use lifecycle_command::*;
mod command_revival;
pub use command_revival::{validate_command_revival_transition, CommandRevivalStore};
mod launch_command;
pub use launch_command::*;
pub mod checkpoint_capture;
mod lifecycle_execution;
pub use lifecycle_execution::*;
mod custom_runtime;
pub use cma_sandbox_domain::store::runtime_activity;
pub use custom_runtime::*;
pub use runtime_activity::*;
mod maintenance;
pub use maintenance::*;
mod quiet_pause;
pub use quiet_pause::apply_consented_quiet_pause;
#[cfg(test)]
mod agent_work_validation_tests;
mod lifecycle_agent_validation;
mod lifecycle_event_validation;
mod lifecycle_execution_validation;

pub use cma_sandbox_domain::store::{Page, PageRequest, MAX_PAGE_SIZE};
pub const MAX_AGENT_LOG_BATCH_SIZE: usize = 64;

pub use cma_sandbox_domain::store::WorkspaceStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAdmissionKind {
    Manual,
    SandboxProfile,
    Trigger,
    Lifecycle,
}

impl WorkspaceAdmissionKind {
    pub const fn allowed_status(self) -> SandboxStatus {
        match self {
            Self::Manual | Self::Trigger | Self::Lifecycle => SandboxStatus::Active,
            Self::SandboxProfile => SandboxStatus::Provisioning,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WorkspaceAdmission {
    pub binding: Option<super::binding::BindingAdmissionFence>,
    pub workspace: Workspace,
    pub kind: WorkspaceAdmissionKind,
    pub event_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceAdmissionResult {
    Created(Workspace),
    Existing(Workspace),
}
/// Atomic sandbox readiness, lineage/name/limit admission and Created event.
#[async_trait]
pub trait WorkspaceAdmissionStore: Send + Sync {
    async fn admit_workspace(
        &self,
        admission: WorkspaceAdmission,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError>;
    /// Snapshot-only callers keep the ordinary admission contract.
    async fn admit_catalogue_workspace(
        &self,
        admission: WorkspaceAdmission,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        self.admit_workspace(admission).await
    }
    async fn admit_claimed_lifecycle_workspace(
        &self,
        _admission: WorkspaceAdmission,
        _operation: &str,
        _token: &str,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        Err(SandboxStoreError::Unavailable(
            "claimed Workspace admission is unsupported".into(),
        ))
    }
    /// Explicitly recover only an original never-ready Workspace; all guards are atomic.
    async fn begin_workspace_prepare_recovery(
        &self,
        id: &WorkspaceId,
        caller: &crate::Caller,
        operation_id: &str,
        now: String,
    ) -> Result<Workspace, SandboxStoreError>;
    /// Fence new child admission and durably schedule removal, including child cleanup.
    async fn begin_workspace_removal(
        &self,
        id: &WorkspaceId,
        owner: &SubjectId,
        now: String,
    ) -> Result<Workspace, SandboxStoreError>;
}

pub use cma_sandbox_domain::store::WorktreeStore;

mod transactions;
pub use transactions::{
    operator_retirement_operation_id, DirectRetireWithClaim, RepositoryPreparationRuntime,
    RetireOutcomeEncoder, SandboxTransaction, SandboxTransactionError, SandboxTransactionOutcome,
    SandboxTransactionStore,
};

#[derive(Clone, Default)]
pub struct InMemorySandboxStore {
    #[cfg(test)]
    log_rows_read: Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(test)]
    artifact_body_reads: Arc<std::sync::atomic::AtomicUsize>,
    managed_runtime_version: Option<String>,
    managed_machine_runtime_version: Option<String>,
    machine_runtime_update_scope_blocked: bool,
    #[cfg(test)]
    desktop_runtime_version: Option<String>,
    state: Arc<Mutex<State>>,
    profiles: crate::profiles::InMemoryProfileStore,
}

type WorkspaceEffectState = cma_sandbox_domain::workspace_effect::WorkspaceEffect<
    WorkspaceEffectTarget,
    AgentId,
    WorktreeId,
    WorkspaceDirectoryRemoval,
>;

#[derive(Clone, PartialEq, Eq)]
struct WorkspaceEffectTarget {
    runtime: String,
    generation: u64,
    boot: String,
    home: String,
}

#[derive(Clone)]
struct WorkspaceDirectoryRemoval {
    home_identity: String,
    paths: Vec<(String, String)>,
}

#[derive(Clone, Default)]
struct State {
    domain: cma_sandbox_domain::store::MemoryState<
        layer3_adapter::agent_sandbox::NativePoolClaimRequest,
    >,
    admission_control: crate::admission::AdmissionControl,
    admission_audit: Vec<crate::ActivityRecord>,
    admission_history: Vec<crate::admission::AdmissionChange>,
    retained_reopen_receipts: HashMap<SandboxId, Vec<super::RetainedReopenReceipt>>,
    suggestions: HashMap<String, super::suggestions::SuggestionWork>,
    binding_association_index: std::collections::BTreeMap<(SubjectId, AgentId, String), ()>,
    binding_resets: HashMap<String, super::binding::ConversationResetState>,
    binding_key_history: std::collections::HashSet<String>,
    bindings: std::collections::BTreeMap<String, super::binding::ProviderBinding>,
    binding_conversations: std::collections::BTreeMap<String, super::binding::BindingConversation>,
    agent_artifacts: HashMap<String, super::agent_artifacts::StoredAgentArtifact>,
    agent_channel_usage: HashMap<AgentId, super::channel_usage::StoredAgentChannelUsage>,
    channel_usage_events:
        std::collections::BTreeMap<(AgentId, u64), super::channel_usage::ChannelUsageEvent>,
    channel_usage_operations: HashMap<String, (AgentId, u64)>,
    channel_usage_bindings: HashMap<String, (AgentId, u64)>,
    resource_policies: HashMap<SandboxId, crate::resource_access::ResourcePolicyRecord>,
    resource_shares: HashMap<String, crate::resource_access::ShareMutationReceipt>,
    resource_share_commands: HashMap<String, crate::resource_access::ShareMutationReceipt>,
    sandbox_controls: HashMap<crate::ids::SandboxCommandId, super::control::SandboxControlRecord>,
    sandbox_control_keys: HashMap<(String, String), crate::ids::SandboxCommandId>,
    agent_commands: HashMap<crate::ids::AgentCommandId, super::agent_io::AdmittedAgentCommand>,
    targeted_controls: HashMap<crate::ids::AgentCommandId, super::agent_io::TargetedControlBinding>,
    queued_input_edits: HashMap<crate::ids::AgentCommandId, super::agent_io::QueuedInputBinding>,
    queued_interrupts: HashMap<crate::ids::AgentCommandId, super::agent_io::QueuedInterruptBinding>,
    queued_cancellations:
        HashMap<crate::ids::AgentCommandId, super::agent_io::QueuedCancellationBinding>,
    command_authorization_audits:
        std::collections::BTreeMap<String, super::agent_io::CommandAuthorizationAudit>,
    agent_command_keys: HashMap<(String, String), crate::ids::AgentCommandId>,
    agent_command_orders: HashMap<AgentId, super::agent_io::CommandLane>,
    #[cfg(test)]
    held_runtime_target: Option<String>,
    #[cfg(test)]
    expected_recovery_release: Option<layer3_adapter::ReleasedRuntime>,
    admitted_runtime_releases: HashMap<SandboxId, layer3_adapter::ReleasedRuntime>,
    workspace_effects: HashMap<WorkspaceId, WorkspaceEffectState>,
    agent_startup: HashMap<AgentId, agent_lifecycle::MemoryAgentStartup>,
    sandbox_admissions:
        HashMap<(SubjectId, String, String), (SandboxId, SandboxAdmissionName, String)>,
    agent_message_checkpoints: HashMap<AgentId, AgentMessageCheckpoint>,
    agent_retained_output: HashMap<AgentId, AgentMessageCheckpoint>,
    checkpoints: HashMap<(SandboxId, u64), super::SandboxCheckpointRef>,
}

impl InMemorySandboxStore {
    #[cfg(test)]
    pub(crate) fn artifact_body_reads(&self) -> usize {
        self.artifact_body_reads
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(crate) fn log_rows_read(&self) -> usize {
        self.log_rows_read.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn with_profiles(profiles: crate::profiles::InMemoryProfileStore) -> Self {
        Self {
            profiles,
            ..Self::default()
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

mod admin_memory;
mod hierarchy_memory;
mod memory;
