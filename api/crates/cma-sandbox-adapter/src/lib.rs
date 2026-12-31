//! Layer 3 sandbox lifecycle and ACP conversation boundary.
//!
//! Layer 2 maps its durable model into the neutral request types exported here.
//! Hosted implementations transport those requests to a runtime supervisor;
//! agent-specific filesystem and launch conventions remain in their own module.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod aborted_cleanup_rules;
mod create;
mod native_ownership;
pub mod receiver_renewal;
pub mod released_runtime;
mod retry;
mod scheduling;

pub use create::{
    allocation_create_action, create_disposition, AllocationCreateAction, CreateDisposition,
    CreateEvidence, CreatePolicy,
};
pub use native_ownership::cleanup_member::{
    cleanup_member_action, cleanup_member_owned, CleanupMemberAction, NativeOwnerReference,
    ObservedCleanupMember,
};
pub use native_ownership::direct_pod::{
    direct_pod_absence_version, direct_pod_disposition, DirectPodDisposition,
    DIRECT_POD_ABSENCE_FALLBACK,
};
pub use native_ownership::inventory_gate::{
    inventory_claim_record, inventory_identity_count_allowed, inventory_page_progress,
    inventory_page_token, inventory_page_version, InventoryClaimRecord, InventoryPageRefusal,
};
pub use retry::{native_pool_write, NATIVE_POOL_API_VERSION};
pub use scheduling::classes as scheduling_classes;

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

extern crate self as cma_sandbox_adapter;

mod adapter;
mod agent;
pub use agent_process_identity::AgentProcessAction;
use cma_runtime_wire::agent_process_identity;
mod agent_attachment;
pub mod agent_capacity_recovery;
mod agent_filesystem;
#[cfg(test)]
mod allocation_probe;
pub mod archive_source;
pub mod binding_diagnostics;
mod browser;
use cma_runtime_wire::browser_control;
pub mod file_read_diagnostics {
    pub use cma_sandbox_contract::file_read_diagnostics::{
        measure, scope, transport, Outcome, Stage, TransportPhase,
    };

    pub(crate) use cma_sandbox_contract::file_read_diagnostics::measure_by_result;
}
pub mod file_receiver_retry {
    pub use cma_sandbox_contract::file_receiver_retry::{scope_conditional_write, scope_read};

    pub(crate) use cma_sandbox_contract::file_receiver_retry::{deadline, take};
}
pub mod permanent_custody;
pub mod stale_turn;
pub use agent_skill_install::{
    AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSkillUpgrade,
    AgentSkillUpgradeRefusal, MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS,
};
pub use browser::{
    BrowserAdapter, BrowserFrame, BrowserObservation, BrowserOperation, BrowserReceipt,
    BrowserRequest, BrowserState,
};
pub use browser_control::*;
use cma_runtime_wire::agent_skill_install;
mod capabilities;
use cma_runtime_wire::checkpoint;
mod conversation;
use cma_sandbox_contract::conversation_observation;
pub mod create_allocation;
pub mod terminal_observation;
mod tool_diff {
    pub(crate) use cma_sandbox_contract::tool_diff::reported_diffs;
}
#[cfg(test)]
mod tool_diff_tests;
pub use conversation_observation::{
    ConversationDescriptionInput, ConversationDescriptionSource, ConversationMetadata,
    ConversationUsage,
};
mod conversation_channel;
mod error;
mod home_finality;
mod home_snapshot;
mod home_snapshot_export;
mod home_snapshot_job;
mod home_snapshot_view;
mod home_volume;
mod home_volume_router;
mod inspection_admission;
pub mod runtime_request_audit {
    pub use cma_sandbox_contract::runtime_request_audit::{
        record_remove_workspace_attempt, STARTUP_MARKER, TARGET,
    };
}
mod runtime_startup {
    pub use cma_sandbox_contract::error::RuntimeStartupFailureClass;
    pub use cma_sandbox_contract::runtime_startup::{RuntimeStartupFailure, RuntimeStartupProbe};

    pub(crate) use cma_sandbox_contract::runtime_startup::{
        StartupHistory, StartupIncarnation, StartupTermination,
    };
}

#[cfg(test)]
mod runtime_startup_tests;
pub use inspection_admission::{InspectionAdmission, InspectionRelease};
mod inventory_cursor;
use cma_runtime_wire::github_repository_scope;
pub use inventory_cursor::InventoryCursor;
pub mod ingress_budget;
pub mod kube_requests;
mod prepared_agent_status;
use cma_runtime_wire::prompt_identity;
mod provider_finality;
pub mod recovery_diagnostics;
#[doc(hidden)]
pub mod reopen_diagnostics;
pub mod resource_execution_protocol;
#[path = "hosted/retained_output_identity.rs"]
pub mod retained_output_identity;
mod runtime;
pub mod runtime_bootstrap;
pub mod runtime_control_relay;
pub use cma_runtime_wire::runtime_ledger_collection;
pub use cma_runtime_wire::runtime_ledger_maintenance;
pub mod runtime_ledger_retirement;
mod runtime_ledger_status;
mod runtime_output;
mod runtime_output_update;
mod runtime_recovery;
mod runtime_startup_policy;
mod runtime_status;
pub use github_repository_scope::{GithubRepositoryScope, GithubRepositoryScopeNeed};
pub mod runtime_versions;
mod tool_proxy;
#[cfg(feature = "qualification-hooks")]
pub mod warm_pool_qualification {
    pub use cma_sandbox_contract::warm_pool_qualification::{
        install_claim_created_hook, ClaimCreatedHook, CreatedClaim,
    };

    pub(crate) use cma_sandbox_contract::warm_pool_qualification::claim_created;
}
use cma_runtime_wire::workspace;
pub mod workspace_prepare_observation {
    pub use cma_sandbox_contract::workspace_prepare_observation::{
        observe, Code, Observation, Stage,
    };

    pub(crate) use cma_sandbox_contract::workspace_prepare_observation::{
        initialize_rpc, inspection, invalid_receipt, native_transport,
    };
}
mod workspace_removal;

pub use cma_sandbox_contract::DesktopFrame;

#[async_trait::async_trait]
pub trait DesktopConnection: Send {
    async fn recv(&mut self) -> Result<Option<DesktopFrame>>;
    async fn send(&mut self, frame: DesktopFrame) -> Result<()>;

    /// An independent control port keeps lease renewal out of the frame loop.
    fn ownership_control(&self) -> Option<std::sync::Arc<dyn DesktopOwnershipControl>> {
        None
    }
}

pub type DesktopConnectionHandle = Box<dyn DesktopConnection>;

pub mod desktop_ownership;
pub use desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge, DesktopOwnershipControl};

pub mod agent_sandbox;
pub mod codex;
pub mod hosted;
pub mod provider;
pub mod wire;

pub use adapter::{RetainedAgentSettings, RetainedChoiceRestore, SandboxAdapter};
pub use agent::{
    AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentHomeRequest, AgentLaunch,
    AgentOpenRequest, AgentSkill, AgentSlot, ConversationSnapshot, HomeFile, HomeSymlink,
    PermissionLevel, ReasoningEffort, RuntimeOptions, SkillArchive, ThinkingEffort,
};
pub use capabilities::{
    AdapterCapabilities, RuntimeContract, RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};
pub use checkpoint::{CheckpointReceipt, WriterState};
pub use cma_sandbox_contract::agent_provider::ModelConnectionServices;
pub use cma_sandbox_contract::provider_selection::AgentProvider;
pub use cma_sandbox_contract::revive_receiver::PreparedReviveScope;
pub use conversation::{
    has_reported_initial_output, reported_tool_call_text, reported_tool_exit_code,
    reported_tool_text, AvailableCommand, AvailableCommandsUpdate, ContentBlock, ContentChunk,
    ConversationChannel, ConversationId, ConversationInput, ConversationInputGuard,
    ConversationInputSender, ConversationSendOutcome, ConversationSettingsSupport,
    ConversationUpdate, MessageId, PermissionDecision, PermissionLocator, PermissionOption,
    PermissionOptionId, PermissionOptionKind, PermissionRequest, PromptResponse,
    RequestPermissionRequest, SessionUpdate, ToolCall, ToolCallContent, ToolCallId, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields, ToolKind, TurnEvidence, TurnScopedEvidence,
    TurnStopReason, TurnUsage, UsageUpdate,
};
pub use error::RuntimeCapacityKind;
pub use error::{AdapterError, Result, RuntimeContractMismatch, RuntimeTargetStartupExit};
pub use home_finality::{
    HomeCleanupScope, HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt,
};
pub use home_snapshot::{
    HomeSnapshotInventoryEntry, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest,
    HomeSnapshotStore,
};
pub use home_snapshot_export::{
    decode_snapshot_export_input, same_snapshot_export_record, HomeSnapshotConversationIdentity,
    HomeSnapshotExportConversation, HomeSnapshotExportReceipt, HomeSnapshotExportRequest,
    MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
};
pub use home_snapshot_job::{
    HomeSnapshotExportJobInventoryEntry, HomeSnapshotExportJobObservation,
    HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt, HomeSnapshotExportJobRequest,
    HomeSnapshotExportJobStore,
};
pub use home_snapshot_view::{
    HomeSnapshotViewInventoryEntry, HomeSnapshotViewObservation, HomeSnapshotViewReceipt,
    HomeSnapshotViewStore,
};
pub use home_volume::{
    HomePreparation, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, NativeHomeFinality,
};
pub use home_volume_router::RoutedHomeVolumes;
pub use prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest};
pub use prompt_identity::PromptIdentity;
pub use provider_finality::{
    provider_request_digest, RuntimeFinalityReceipt, RuntimeProviderIncarnation,
    RuntimeProvisionReceipt,
};
pub use released_runtime::{
    released_image, PinnedReleasedRuntime, ReleasedRuntimeImage,
};
pub use cma_sandbox_contract::released_runtime::{
    ReleasedLaneRevisions, ReleasedRuntime, ReleasedRuntimeSource, StaleReleasedRuntime,
};
pub use runtime::PlatformServiceRoute;
pub use runtime::{
    CommandReceipt, GithubCredentialRoute, RetainedRuntimeAuthority, RuntimeAdoptionRequest,
    RuntimeCredential, RuntimeHandle, RuntimeImage, RuntimeInspection, RuntimeLifecycle,
    RuntimeObservation, RuntimeProvisionRequest, RuntimeTermination, RuntimeTransitionAction,
    RuntimeTransitionPermit, SandboxCapacity, SandboxSpec, DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    DEFAULT_COMMAND_TIMEOUT_SECONDS, DEFAULT_HOME_DIRECTORY, DEFAULT_SUPERVISOR_PROGRAM,
    DEFAULT_TOTAL_TIMEOUT_SECONDS,
};
pub use runtime_ledger_status::{
    RuntimeLedgerCounters, RuntimeLedgerObservation, RuntimeLedgerStatus,
    RUNTIME_LEDGER_STATUS_MEDIA_TYPE,
};
pub use runtime_output::{RuntimeOutputReceipt, RuntimeOutputSource};
pub use runtime_output_update::RuntimeOutputUpdate;
pub use runtime_recovery::{
    NonexecutingRecoveryVerification, RecoveryConversation, RecoveryConversationHistory,
    RuntimeRecovery, RuntimeRecoveryInspection, RuntimeRecoveryInspectionError,
    RuntimeRecoveryInspectionRequest, RuntimeRecoveryQuiescence, RuntimeRecoveryQuiescenceRequest,
};
pub use runtime_startup::{RuntimeStartupFailure, RuntimeStartupFailureClass, RuntimeStartupProbe};
pub use runtime_startup_policy::{
    RetainedStartupPolicyControl, RetainedStartupPolicyExpectation,
    RetainedStartupPolicyPredecessor, RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade,
    RuntimeStartupPolicyObservation, RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE,
};
pub use runtime_status::{
    valid_home_identity, ResourceReading, RuntimeStatus, RuntimeStatusRequest,
};
pub use tool_proxy::{ToolProxyRequest, ToolProxyStatus, LOCAL_TOOL_PROXY_URL};
pub use workspace::{
    public_repository_archive_url, SetupReceipt, WorkspaceReceipt, WorkspaceRemoveReceipt,
    WorkspaceRemoveRequest, WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource,
    WorktreeReceipt, WorktreeRef, WorktreeRemoveReceipt, WorktreeRequest,
};
pub use workspace_removal::{
    same_runtime_writer, WorkspaceRemovalObservation, WorkspaceRemovalOutcome,
    WorkspaceRemovalRequest, WorkspaceRemovalSupport, WORKSPACE_REMOVAL_PROTOCOL,
};

pub use agent_attachment::{
    AgentAttachmentReceipt, AgentAttachmentRequest, AgentAttachmentUpload,
    AGENT_ATTACHMENT_DIRECTORY, MAX_AGENT_ATTACHMENT_BYTES,
};
pub use agent_filesystem::{
    valid_identity as valid_agent_filesystem_identity, valid_path as valid_agent_file_path,
    AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileEntry, AgentFileKind,
    AgentFileListReceipt, AgentFileListRequest, AgentFileReadReceipt, AgentFileReadRequest,
    AgentFileRenameReceipt, AgentFileRenameRequest, AgentFileWriteReceipt, AgentFileWriteRequest,
    MAX_AGENT_FILE_BYTES, MAX_AGENT_FILE_ENTRIES,
};
pub mod owner_control;
pub mod owner_protocol;
pub mod receiver_failure;
mod runtime_retirement;
pub use runtime_retirement::{
    RetirementPod, RetirementReceiverProbe, RuntimeAllocationAbsence, RuntimeRetirement,
};
pub mod sandbox_metrics;

// Shared immutable archive locator; core persistence and runtime use one shape.
use cma_runtime_wire::runtime_ledger_collection_artifact;
pub use runtime_ledger_collection_artifact::{
    LedgerCollectionArtifactReferenceV1, LEDGER_COLLECTION_ARTIFACT_FORMAT,
};
