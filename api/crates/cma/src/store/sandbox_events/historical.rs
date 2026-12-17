use layer2_core::ids::SandboxId;
use layer2_core::sandbox::{
    SandboxEvent, SandboxEventKind, SandboxUnpublishedRecoveryProof, TypedFailure,
};
use mongodb::bson::Document;
use serde::Deserialize;

use crate::store::sandbox_mongo::read_record;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSandboxEvent {
    sandbox_id: SandboxId,
    seq: u64,
    appended_at: String,
    kind: Document,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum HistoricalSandboxEvent {
    WorkStepCompleted {
        #[serde(rename = "step")]
        _step: StoredAction,
    },
    WorkStepFailed {
        #[serde(rename = "step")]
        _step: StoredAction,
        #[serde(rename = "failure")]
        _failure: TypedFailure,
    },
    CheckpointSealed {
        #[serde(rename = "object_reference")]
        _object_reference: String,
    },
    StatusChanged {
        from: StoredStatus,
        to: StoredStatus,
    },
    RuntimeRecoveryAdmitted {
        previous_status: StoredStatus,
        #[serde(rename = "target_runtime_version")]
        _target_runtime_version: String,
        #[serde(rename = "proof")]
        _proof: Box<SandboxUnpublishedRecoveryProof>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum StoredStatus {
    Provisioning,
    #[serde(rename = "installing")]
    LegacyProvisioning,
    Active,
    Pausing,
    Paused,
    Reviving,
    #[serde(rename = "credential_rotating")]
    LegacyRotation,
    Rotating,
    Failed,
    Retiring,
    Retired,
}

impl StoredStatus {
    fn is_retired_spelling(&self) -> bool {
        matches!(self, Self::LegacyProvisioning | Self::LegacyRotation)
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "kind", content = "index", rename_all = "snake_case")]
enum StoredAction {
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

pub(super) fn read_historical_event(document: &Document) -> Result<Option<SandboxEvent>, String> {
    let stored: StoredSandboxEvent = read_record(document)?;
    let Ok(tag) = stored.kind.get_str("type") else {
        return Ok(None);
    };
    if !matches!(
        tag,
        "work_step_completed"
            | "work_step_failed"
            | "checkpoint_sealed"
            | "status_changed"
            | "runtime_recovery_admitted"
    ) {
        return Ok(None);
    }
    let kind: HistoricalSandboxEvent =
        mongodb::bson::deserialize_from_document(stored.kind.clone())
            .map_err(|err| err.to_string())?;
    let archived = match kind {
        HistoricalSandboxEvent::StatusChanged { from, to } => {
            from.is_retired_spelling() || to.is_retired_spelling()
        }
        HistoricalSandboxEvent::RuntimeRecoveryAdmitted {
            previous_status, ..
        } => previous_status.is_retired_spelling(),
        _ => true,
    };
    if !archived {
        return Ok(None);
    }
    let kind =
        mongodb::bson::deserialize_from_document(stored.kind).map_err(|err| err.to_string())?;
    Ok(Some(SandboxEvent {
        sandbox_id: stored.sandbox_id,
        seq: stored.seq,
        appended_at: stored.appended_at,
        kind: SandboxEventKind::Historical(kind),
    }))
}
