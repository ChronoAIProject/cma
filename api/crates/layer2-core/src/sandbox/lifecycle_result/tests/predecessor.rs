// Frozen lifecycle reader/writer from 02cde5df6, before #2393.
use crate::sandbox::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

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
    pub operation: Option<Map<String, Value>>,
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

/// The predecessor's stored capture envelope remains readable after the online
/// checkpoint worker and its work state are removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckpointCaptureRecord {
    authority: Map<String, Value>,
    runtime: RuntimeBinding,
    checkpoint_epoch: u64,
    phase: CheckpointCapturePhase,
    work: Map<String, Value>,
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
    let mut unknown_phase = document;
    unknown_phase["checkpoint_capture"]["phase"] = "publish".into();
    assert!(serde_json::from_value::<PredecessorLifecycle>(unknown_phase).is_err());
}
