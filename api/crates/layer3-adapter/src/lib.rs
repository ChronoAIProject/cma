//! Layer 3 sandbox lifecycle and ACP conversation boundary.
//!
//! Layer 2 maps its durable model into the neutral request types exported here.
//! Hosted implementations transport those requests to a runtime supervisor;
//! agent-specific filesystem and launch conventions remain in their own module.

use cma_runtime_wire::agent;
pub use agent_process_identity::AgentProcessAction;
use cma_runtime_wire::agent_process_identity;
use cma_runtime_wire::agent_attachment;
pub use cma_sandbox_adapter::agent_capacity_recovery;
use cma_runtime_wire::agent_filesystem;
#[cfg(test)]
#[path = "../../cma-sandbox-contract/src/allocation_probe.rs"]
mod allocation_probe;
pub mod archive_source {
    pub use cma_sandbox_adapter::archive_source::{
        publish_private_file, read_private_file, Entry, Kind, RestoreTree, Result, SnapshotTree,
        SourceMetadata, SourceReader, CHUNK_BYTES,
    };
}
pub mod binding_diagnostics;
use cma_sandbox_contract::browser;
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
pub mod permanent_custody {
    pub use cma_sandbox_adapter::permanent_custody::{
        digest, CustodyPolicy, GcsCustody, ObjectReceipt, PermanentCustody, Result, MAX_OBJECT_BYTES,
    };
}
pub use cma_sandbox_adapter::stale_turn;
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
use cma_runtime_wire::capabilities;
use cma_runtime_wire::checkpoint;
mod conversation;
use cma_sandbox_contract::conversation_observation;
pub use cma_sandbox_adapter::create_allocation;
pub use cma_sandbox_contract::terminal_observation;
mod tool_diff {
    pub(crate) use cma_sandbox_contract::tool_diff::reported_diffs;
}
#[cfg(test)]
mod tool_diff_tests;
pub use conversation_observation::{
    ConversationDescriptionInput, ConversationDescriptionSource, ConversationMetadata,
    ConversationUsage,
};
use cma_sandbox_contract::conversation_channel;
mod error {
    pub use cma_sandbox_contract::error::{
        AdapterError, Result, RuntimeCapacityKind, RuntimeContractMismatch, RuntimeTargetStartupExit,
    };

    #[cfg(test)]
    mod tests;
}
mod home_snapshot_export {
    pub use cma_sandbox_adapter::{HomeSnapshotConversationIdentity, HomeSnapshotExportConversation, HomeSnapshotExportReceipt, HomeSnapshotExportRequest, MAX_SNAPSHOT_EXPORT_CONVERSATIONS};
}
use cma_sandbox_contract::inspection_admission;
pub use cma_sandbox_contract::runtime_request_audit;
mod runtime_startup {
    pub(crate) use cma_sandbox_contract::runtime_startup::{StartupHistory, StartupIncarnation, StartupTermination};
    pub use cma_sandbox_contract::error::{
        RuntimeStartupFailure, RuntimeStartupFailureClass, RuntimeStartupProbe,
    };

    #[cfg(test)]
    mod tests;
}
#[cfg(test)]
mod runtime_startup_tests;
pub use inspection_admission::{InspectionAdmission, InspectionRelease};
use cma_sandbox_contract::inventory_cursor;
use cma_runtime_wire::github_repository_scope;
pub use inventory_cursor::InventoryCursor;
pub mod ingress_budget;
pub mod kube_requests {
    /// Count each attempt and preserve the single-send contract for marked Creates.
    pub use cma_sandbox_adapter::connection::standard_client as client;
    pub use cma_sandbox_adapter::kube_requests::{
        initialize, KubeRequestCounter, KubeRequestLayer, KUBE_REQUESTS,
    };
}
use cma_runtime_wire::prepared_agent_status;
use cma_runtime_wire::prompt_identity;
#[path = "provider_receipt_exports.rs"]
mod provider_finality;
pub use cma_sandbox_contract::recovery_diagnostics;
use cma_sandbox_contract::released_runtime;
#[doc(hidden)]
pub use cma_sandbox_contract::reopen_diagnostics;
pub mod resource_execution_protocol {
    pub use cma_runtime_wire::resource_execution_protocol::{
        ExecutionCapabilities, ExecutionOperation, ReceiverChallengeV1, CONTROL_ROUTE_PREFIX,
        MAX_LEASE_MS, RENEW_AFTER_MS, STOP_BOUND_MS,
    };
    pub use cma_runtime_wire::resource_execution_protocol::identity::*;

    pub use cma_runtime_wire::resource_execution_protocol::{
        decode_message, sender, version, ProtocolError, ProtocolResult, MAX_MESSAGE_BYTES,
        PROTOCOL_VERSION,
    };
    pub use cma_runtime_wire::resource_execution_protocol::receipts::{
        BarrierReceiptV1, BarrierRequestV1, EffectJournalV1, EffectOperationClass, EffectOutcome,
        NativeStartState, QuiescenceV1, ReleasePermitV1, ReleaseReceiptV1, RevocationKeyV1,
        StopEvidenceKind, StopReason, StopReceiptV1,
    };
    pub use cma_runtime_wire::resource_execution_protocol::{
        ContinuationV1, EffectIntentV1, EffectObservationV1, EffectPermissionV1, ExecutionTicketV1,
        ManagerKey, StartObservationV1,
    };
    pub use cma_sandbox_contract::resource_execution_control::{
        RuntimeExecutionControl, UnsupportedExecutionControl,
    };

    #[cfg(test)]
    mod tests;
}
mod runtime;
pub mod runtime_bootstrap;
pub mod runtime_control_relay;
pub use cma_runtime_wire::runtime_ledger_collection;
pub use cma_runtime_wire::runtime_ledger_maintenance;
pub mod runtime_ledger_retirement {
    pub use cma_runtime_wire::runtime_ledger_retirement::{
        ledger_retired_agent_key, ledger_retired_worktree_key, RuntimeLedgerRetirementSnapshot,
        LEDGER_RETIREMENT_SNAPSHOT_FORMAT, MAX_LEDGER_RETIREMENT_RESOURCES,
        MAX_LEDGER_RETIREMENT_SNAPSHOT_BYTES,
    };
}
use cma_runtime_wire::runtime_ledger_status;
use cma_sandbox_contract::{runtime_output, runtime_output_update};
mod runtime_recovery;
mod runtime_startup_policy;
use cma_runtime_wire::runtime_status;
pub use github_repository_scope::{GithubRepositoryScope, GithubRepositoryScopeNeed};
pub use cma_runtime_wire::runtime_versions;
use cma_runtime_wire::tool_proxy;
#[cfg(feature = "qualification-hooks")]
pub mod warm_pool_qualification {
    pub use cma_sandbox_contract::warm_pool_qualification::{
        install_claim_created_hook, ClaimCreatedHook, CreatedClaim,
    };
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
#[path = "workspace_removal_compat.rs"]
mod workspace_removal;

pub use cma_sandbox_contract::DesktopFrame;

pub use cma_sandbox_contract::{DesktopConnection, DesktopConnectionHandle};

pub mod desktop_ownership;
pub use desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge, DesktopOwnershipControl};

pub mod agent_sandbox;
pub use cma_sandbox_adapter::codex_live as codex;
pub use cma_sandbox_adapter::hosted_live as hosted;
#[path = "provider/module_caller.rs"]
pub mod provider;
pub mod wire {
    #[cfg(test)]
    use serde::Serialize;

    pub use cma_runtime_wire::wire::{
        AgentRef, AgentStartupAccessTool, FencedRequest, WireFailure, WireOperation,
        AGENT_COMPUTER_STATUS_MEDIA_TYPE, AGENT_PROCESS_RESTART_STATUS_MEDIA_TYPE,
        AGENT_RESOURCES_STATUS_MEDIA_TYPE, AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE,
        GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE, GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
    };

    pub use cma_runtime_wire::wire::{FencedReceipt, RequestFrame, ResponseFrame};

    #[cfg(test)]
    #[path = "../wire_tests.rs"]
    mod tests;

    pub mod v4 {
        #[cfg(test)]
        use crate::{wire::FencedRequest, AgentSlot};
        pub use cma_runtime_wire::wire::v4::{
            AgentFault, AgentReopenOutcome, BootstrapPreparedRuntimePayload,
            BootstrapPreparedRuntimeReceipt, BootstrapPreparedRuntimeRequest, BootstrapRuntimePayload,
            BootstrapRuntimeReceipt, BootstrapRuntimeRequest, CommandPlan, ControlRequest, CredentialPlan,
            InitializeWorkspaceCheckpoint, InitializeWorkspaceFailureEvidence,
            InitializeWorkspaceFailureResponse, InitializeWorkspacePayload, InitializeWorkspaceReceipt,
            InitializeWorkspaceRequest, InitializeWorkspaceStage, InstallSkillPayload, InstallSkillReceipt,
            InstallSkillRequest, MutationProvenance, MutationRefusal, PrepareAgentResourcesPayload,
            PrepareAgentResourcesReceipt, PrepareAgentResourcesRequest, PublishedWorkspace,
            PurgeAgentSlotPayload, PurgeAgentSlotReceipt, PurgeAgentSlotRequest, RemoveWorkspacePayload,
            RemoveWorkspaceReceipt, RemoveWorkspaceRequest, ReopenAgent, Reopened, RestartAgentPayload,
            RestartAgentReceipt, RestartAgentRequest, RestoreAndReopenBatchPayload,
            RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest, RetainedDirectoryTombstone,
            RotateCredentialPayload, RotateCredentialReceipt, RotateCredentialRequest, RuntimeIdentity,
            StaleTurnStopRequest, StopAgentPayload, StopAgentReceipt, StopAgentRequest, WorkspacePlan,
            WorktreeTarget, BOOTSTRAP_PREPARED_RUNTIME_PATH, BOOTSTRAP_RUNTIME_PATH,
            INITIALIZE_WORKSPACE_DISCARDED_STATUS, INITIALIZE_WORKSPACE_PATH, OPEN_AGENT_COMPLETE_PATH,
            OPEN_AGENT_NOTICE_PATH, PURGE_AGENT_SLOT_PATH, REMOVE_WORKSPACE_PATH,
            RESTORE_AND_REOPEN_BATCH_PATH,
        };
        #[cfg(test)]
        use serde::Serialize;

        pub use cma_runtime_wire::wire::v4::agent_open::{
            AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
            OpenAgentCompleteRequest, OpenAgentSignInNotice, PreparedAgentResources,
            ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt, ReadOpenAgentNoticeRequest,
        };

        pub use cma_runtime_wire::wire::v4::agent_open::{
            OpenAgentCompleteResponse, ReadOpenAgentNoticeResponse,
        };

        pub use cma_runtime_wire::wire::v4::{
            BootstrapPreparedRuntimeResponse, BootstrapRuntimeResponse, ControlResponse,
            InitializeWorkspaceResponse, InstallSkillResponse, PrepareAgentResourcesResponse,
            PurgeAgentSlotResponse, RemoveWorkspaceResponse, RestartAgentResponse,
            RestoreAndReopenBatchResponse, RotateCredentialResponse, StopAgentResponse,
        };

        #[cfg(test)]
        mod tests;
    }
}

pub use cma_sandbox_contract::{prompt_permission, RetainedAgentSettings, RetainedChoiceRestore};
pub use cma_sandbox_contract::adapter::SandboxAdapter;
pub use cma_sandbox_adapter::ConcreteSandboxAdapterTypes;
pub use agent::{
    AgentCloseRequest, AgentHomePlan, AgentHomeRemoveRequest, AgentHomeRequest, AgentLaunch,
    AgentOpenRequest, AgentSkill, AgentSlot, ConversationSnapshot, HomeFile, HomeSymlink,
    PermissionLevel, ReasoningEffort, RuntimeOptions, SkillArchive, ThinkingEffort,
};
pub use capabilities::{
    AdapterCapabilities, RuntimeContract, RUNTIME_CONTRACT_LABEL,
};
pub use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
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
pub use cma_sandbox_adapter::{
    HomeCleanupScope, HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt,
};
pub use cma_sandbox_adapter::{
    HomeSnapshotInventoryEntry, HomeSnapshotObservation, HomeSnapshotReceipt, HomeSnapshotRequest,
    HomeSnapshotStore,
};
pub use home_snapshot_export::{
    HomeSnapshotConversationIdentity, HomeSnapshotExportConversation, HomeSnapshotExportReceipt,
    HomeSnapshotExportRequest, MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
};
pub use cma_sandbox_adapter::{
    HomeSnapshotExportJobInventoryEntry, HomeSnapshotExportJobObservation,
    HomeSnapshotExportJobPhase, HomeSnapshotExportJobReceipt, HomeSnapshotExportJobRequest,
    HomeSnapshotExportJobStore,
};
pub use cma_sandbox_adapter::{
    HomeSnapshotViewInventoryEntry, HomeSnapshotViewObservation, HomeSnapshotViewReceipt,
    HomeSnapshotViewStore,
};
pub use cma_sandbox_adapter::{
    HomePreparation, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, NativeHomeFinality,
};
pub use cma_sandbox_adapter::RoutedHomeVolumes;
pub use prepared_agent_status::{PreparedAgentStatus, PreparedAgentStatusRequest};
pub use prompt_identity::PromptIdentity;
pub use provider_finality::{
    provider_request_digest, RuntimeFinalityReceipt, RuntimeProviderIncarnation,
    RuntimeProvisionReceipt,
};
pub use released_runtime::{
    released_image, PinnedReleasedRuntime, ReleasedLaneRevisions, ReleasedRuntime,
    ReleasedRuntimeSource, StaleReleasedRuntime,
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
pub mod owner_control {
    pub use cma_sandbox_contract::owner_control::{
        agent_target, v4_agent_target, OwnerControlRoute, OwnerControlRouter,
    };
    pub type ControlRoutes = Vec<(
        std::sync::Arc<OwnerControlRoute>,
        std::sync::Arc<dyn crate::hosted::HostedControlTransport>,
    )>;
}
pub mod owner_protocol;
pub use cma_sandbox_adapter::receiver_failure;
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
