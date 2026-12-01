// Frozen lifecycle reader/writer from 02cde5df6, before #2393.
use crate::sandbox::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PredecessorLifecycle {
    pub next_authority: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_archive:
        Option<crate::sandbox::retirement_archive::RetirementArchiveRequirement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<crate::sandbox::SandboxInterruption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Box<crate::sandbox::SandboxHome>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_recovery: Option<Box<crate::sandbox::SandboxHomeRecovery>>,
    #[serde(default)]
    pub runtime_generation_high_water: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_provision: Option<SandboxRuntimeProvisionReservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_provision: Option<Box<crate::sandbox::SandboxFailedRuntimeProvision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended_runtime: Option<Box<crate::sandbox::RuntimeBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkpoint_capture: Option<CheckpointCaptureRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_checkpoint: Option<Box<crate::sandbox::SandboxBackgroundCheckpoint>>,
    #[serde(default, skip_serializing_if = "checkpoint_epoch_is_unreserved")]
    pub checkpoint_epoch_high_water: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_capture_completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    operation: Option<OperationRecord>,
    #[serde(default)]
    pub checkpoints: SandboxCheckpointHistory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_notice: Option<String>,
    #[serde(default)]
    pub rotation: SandboxRotationAccounting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_update: Option<crate::sandbox::SandboxRuntimeUpdateState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished_recovery: Option<Box<crate::sandbox::SandboxUnpublishedRecoveryState>>,
    /// Remains set until this recovery incident succeeds or is explicitly retired.
    #[serde(default, skip_serializing_if = "recovery_not_attempted")]
    pub unpublished_recovery_attempted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "purpose", rename_all = "snake_case", deny_unknown_fields)]
enum OperationRecord {
    Pause {
        authority: OperationAuthority,
        phase: PausePhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint_epoch: Option<u64>,
    },
    Revive {
        authority: OperationAuthority,
        phase: RevivePhase,
        cause: ReviveCause,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint_epoch: Option<u64>,
    },
    ImageRotation {
        authority: OperationAuthority,
        phase: RotationPhase,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checkpoint_epoch: Option<u64>,
        target_runtime_version: String,
        identity: RotationIdentity,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OperationAuthority {
    operation_id: String,
    generation: u64,
    requested_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writer_resume_token: Option<String>,
    #[serde(default)]
    writer_resume_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PausePhase {
    CaptureAndPublishCheckpoint,
    PauseAgents,
    TeardownRuntime,
    PublishPaused,
    ResumeWriters,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RevivePhase {
    CheckpointVerification,
    RuntimeProvisioning,
    CredentialDelivery,
    HomeRestore,
    ConversationReopen,
    QueuedMessageDelivery,
    PublishActive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReviveCause {
    AgentMessage,
    WorkspaceCreation,
    AgentCreation,
    ExplicitRequest,
    TriggerLaunch,
    ImageDrift,
    RuntimeLost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RotationPhase {
    CaptureAndPublishCheckpoint,
    PauseAgents,
    TeardownRuntime,
    CheckpointVerification,
    RuntimeProvisioning,
    CredentialDelivery,
    HomeRestore,
    ConversationReopen,
    QueuedMessageDelivery,
    PublishActive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RotationIdentity {
    sandbox_id: String,
    owner: String,
    profile_id: String,
    profile_revision: u32,
    profile_digest: String,
    agents: Vec<RotationAgentIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RotationAgentIdentity {
    agent_id: String,
    workspace_id: String,
    worktree_id: String,
    conversation_id: String,
}

/// The predecessor's stored capture envelope remains readable after the online
/// checkpoint worker and its work state are removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointCaptureRecord {
    authority: OperationAuthority,
    runtime: RuntimeBinding,
    checkpoint_epoch: u64,
    phase: CheckpointCapturePhase,
    work: CheckpointWorkRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointWorkRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    authority_protocol: Option<CheckpointWorkProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    execution: Option<CheckpointWorkExecution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prepared_installation_digest: Option<String>,
    step: CheckpointWorkKind,
    ready_at: String,
    next_fence: u64,
    attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lease: Option<CheckpointWorkLease>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum CheckpointWorkProtocol {
    #[serde(rename = "renewed_v1")]
    Renewed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointWorkExecution {
    command_timeout_seconds: u64,
    total_timeout_seconds: u64,
    clone_depth: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "index", rename_all = "snake_case")]
enum CheckpointWorkKind {
    ProvisionRuntime,
    RunInstall,
    MintInitialCredential,
    DeliverInitialCredential,
    CreateProfileWorkspace(u16),
    Activate,
    WaitForCredentialRotation,
    MintRotatedCredential,
    DeliverRotatedCredential,
    RevokeRotatedCredential,
    FinishCredentialRotation,
    RunLifecycleOperation,
    StopAgents,
    RevokeRetirementCredentials,
    TeardownRuntime,
    MarkRetired,
    RetryRetiredRevocations,
    WaitForPurge,
    Purge,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointWorkLease {
    holder: String,
    fence: u64,
    expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CheckpointCapturePhase {
    Capture,
    ResumeWriters,
}

fn checkpoint_epoch_is_unreserved(epoch: &u64) -> bool {
    *epoch == 0
}

fn recovery_not_attempted(attempted: &bool) -> bool {
    !attempted
}

#[test]
fn predecessor_retains_the_stored_operation_fields() {
    let document = serde_json::json!({
        "next_authority": 2,
        "operation": {
            "purpose": "pause",
            "phase": "capture_and_publish_checkpoint",
            "authority": {
                "operation_id": "sandbox-lifecycle-v1:sandbox:1",
                "generation": 1,
                "requested_at": "2026-01-01T00:00:00Z",
                "writer_resume_token": "historical-resume-token",
                "writer_resume_generation": 0
            },
            "checkpoint_epoch": 4
        }
    });
    let record: PredecessorLifecycle = serde_json::from_value(document.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(record).unwrap()["operation"],
        document["operation"]
    );

    let mut unknown_purpose = document.clone();
    unknown_purpose["operation"]["purpose"] = "unknown".into();
    assert!(serde_json::from_value::<PredecessorLifecycle>(unknown_purpose).is_err());

    let mut missing_authority = document;
    missing_authority["operation"]
        .as_object_mut()
        .unwrap()
        .remove("authority")
        .unwrap();
    assert!(serde_json::from_value::<PredecessorLifecycle>(missing_authority).is_err());
}

#[test]
fn predecessor_preserves_pending_checkpoint_writer_release() {
    let document = serde_json::json!({
        "next_authority": 2,
        "checkpoint_capture": {
            "authority": {
                "operation_id": "sandbox-lifecycle-v1:sandbox:1",
                "generation": 1,
                "requested_at": "2026-01-01T00:00:00Z",
                "writer_resume_token": "historical-resume-token",
                "writer_resume_generation": 0
            },
            "runtime": {
                "runtime_id": "runtime",
                "runtime_version": "image",
                "provision_generation": 4,
                "bound_at": "2026-01-01T00:00:00Z"
            },
            "checkpoint_epoch": 4,
            "phase": "resume_writers",
            "work": {
                "authority_protocol": "renewed_v1",
                "execution": {
                    "command_timeout_seconds": 600,
                    "total_timeout_seconds": 1800,
                    "clone_depth": 50
                },
                "prepared_installation_digest": "historical-digest",
                "step": {"kind": "run_lifecycle_operation"},
                "ready_at": "2026-01-01T00:00:01Z",
                "next_fence": 3,
                "attempts": 1,
                "lease": {
                    "holder": "worker",
                    "fence": 2,
                    "expires_at": "2026-01-01T00:00:30Z"
                }
            }
        }
    });
    let predecessor: PredecessorLifecycle = serde_json::from_value(document.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(predecessor).unwrap()["checkpoint_capture"],
        document["checkpoint_capture"]
    );
    let mut unknown_phase = document.clone();
    unknown_phase["checkpoint_capture"]["phase"] = "publish".into();
    assert!(serde_json::from_value::<PredecessorLifecycle>(unknown_phase).is_err());

    let original_work = &document["checkpoint_capture"]["work"];
    for (key, replacement) in [
        ("step", serde_json::json!({"kind": "unknown"})),
        (
            "step",
            serde_json::json!({"kind": "create_profile_workspace"}),
        ),
        (
            "step",
            serde_json::json!({"kind": "create_profile_workspace", "index": "2"}),
        ),
        ("ready_at", serde_json::json!(5)),
        ("next_fence", serde_json::json!(-1)),
        ("attempts", serde_json::json!("1")),
        ("authority_protocol", serde_json::json!("unknown")),
        ("execution", serde_json::json!({})),
        (
            "lease",
            serde_json::json!({"holder": "worker", "expires_at": "2026-01-01T00:00:30Z"}),
        ),
        ("unexpected", serde_json::json!(true)),
    ] {
        let mut bad = original_work.clone();
        bad[key] = replacement;
        assert!(
            serde_json::from_value::<CheckpointWorkRecord>(bad).is_err(),
            "{key}"
        );
    }
    assert!(serde_json::from_value::<CheckpointWorkRecord>(serde_json::json!({})).is_err());
    for key in ["step", "ready_at", "next_fence", "attempts"] {
        let mut missing = original_work.clone();
        missing.as_object_mut().unwrap().remove(key).unwrap();
        assert!(
            serde_json::from_value::<CheckpointWorkRecord>(missing).is_err(),
            "{key}"
        );
    }
    for (key, replacement) in [
        ("fence", serde_json::json!("2")),
        ("holder", serde_json::json!(17)),
        ("extra", serde_json::json!(true)),
    ] {
        let mut bad = original_work.clone();
        bad["lease"][key] = replacement;
        assert!(
            serde_json::from_value::<CheckpointWorkRecord>(bad).is_err(),
            "lease.{key}"
        );
    }

    let mut minimal = original_work.clone();
    let fields = minimal.as_object_mut().unwrap();
    for key in [
        "lease",
        "authority_protocol",
        "execution",
        "prepared_installation_digest",
    ] {
        fields.remove(key).unwrap();
    }
    minimal["step"] = serde_json::json!({"kind": "create_profile_workspace", "index": 2});
    let work: CheckpointWorkRecord = serde_json::from_value(minimal.clone()).unwrap();
    assert_eq!(serde_json::to_value(work).unwrap(), minimal);
}
