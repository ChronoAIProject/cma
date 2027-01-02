use cma_runtime_wire::{runtime::RuntimeHandle, runtime_status::RuntimeStatusRequest};
use crate::{
    adapter::{RuntimeAdoptionRequest, RuntimeObservation, RuntimeTransitionPermit, SandboxAdapterTypes},
    adapter::default_rules::{recovery_inspection_error, INCOMPLETE_RECOVERY_EVIDENCE},
    error::{AdapterError, Result},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoveryConversation {
    pub agent_id: String,
    pub conversation_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoveryConversationHistory {
    pub agent_id: String,
    pub conversation_id: String,
    pub history_sha256: String,
}

#[derive(Debug, Clone)]
pub struct RuntimeRecoveryInspectionRequest<Handle, Identity> {
    pub runtime: Handle,
    pub identity: Identity,
    pub boot_id: String,
    pub conversations: Vec<RecoveryConversation>,
}

#[derive(Debug, Clone)]
pub struct RuntimeRecoveryInspection {
    /// Opaque provider evidence; callers persist it without interpreting it.
    pub provider_plan: serde_json::Value,
    pub provider_plan_sha256: String,
    pub histories: Vec<RecoveryConversationHistory>,
    pub runtime_process_absent: bool,
}

#[derive(Debug, Clone)]
pub struct RuntimeRecoveryQuiescenceRequest<Handle, Identity> {
    pub source: RuntimeRecoveryInspectionRequest<Handle, Identity>,
    /// Already admitted durable lifecycle authority, never a caller-supplied hint.
    pub operation_id: String,
    pub provider_plan: serde_json::Value,
    pub provider_plan_sha256: String,
}

#[derive(Debug, Clone)]
pub struct RuntimeRecoveryQuiescence {
    pub histories: Vec<RecoveryConversationHistory>,
}

/// Retained inputs for verifying stopped execution against the original runtime.
#[derive(Debug, Clone)]
pub struct NonexecutingRecoveryVerification<Adoption> {
    pub source: Adoption,
    pub provider_plan: serde_json::Value,
    pub provider_plan_sha256: String,
}

#[derive(Debug)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum RuntimeRecoveryInspectionError {
    #[cfg_attr(not(verus_keep_ghost), error("{}", INCOMPLETE_RECOVERY_EVIDENCE))]
    Refused,
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Adapter(#[cfg_attr(not(verus_keep_ghost), from)] AdapterError),
}

impl From<RuntimeRecoveryInspectionError> for AdapterError {
    // formal: core — Preserve the exact provider error or return the existing incomplete-evidence refusal. | Error payload projection | Pass the supplied variant's original payload and map the fixed refusal to Rejected. | adapter::default_rules::recovery_inspection_error
    fn from(error: RuntimeRecoveryInspectionError) -> Self {
        let provider_error = match error {
            RuntimeRecoveryInspectionError::Refused => None,
            RuntimeRecoveryInspectionError::Adapter(error) => Some(error),
        };
        recovery_inspection_error(provider_error).unwrap_or_else(|message| Self::Rejected(message.into()))
    }
}

#[async_trait::async_trait]
pub trait RuntimeRecovery<F: SandboxAdapterTypes>: Send + Sync {
    /// Read-only exact provider observation for one persisted runtime handle
    /// using a named provider GET without issuing any fleet inventory LIST.
    // formal: no decision — Return the original fixed provider refusal.
    async fn observe_runtime(&self, _handle: &RuntimeHandle) -> Result<Option<RuntimeObservation>> {
        Err(AdapterError::Unsupported(
            "exact runtime observation is unavailable".into(),
        ))
    }

    /// Read-only proof for reopening already restored, idle conversations.
    /// Requires complete settled history and no Agent/unowned process. This
    /// grants no authority to stop a process or suspend the retained runtime.
    // formal: no decision — Return the original fixed provider refusal.
    async fn inspect_idle_reopen(
        &self,
        _request: &RuntimeRecoveryInspectionRequest<RuntimeHandle, RuntimeStatusRequest>,
    ) -> Result<RuntimeRecoveryInspection> {
        Err(AdapterError::Unsupported(
            "idle conversation reopening proof is unavailable".into(),
        ))
    }

    /// Read-only provider proof for the complete, empty-Agent case. Callers must
    /// establish that scope transactionally; this method grants no mutation authority.
    // formal: no decision — Return the original successful absence.
    async fn inspect_nonexecuting_recovery(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
    ) -> Result<Option<RuntimeRecoveryInspection>> {
        Ok(None)
    }

    /// Refresh stopped-container evidence while retaining the admitted immutable
    /// runtime/request/home source, then verify that exact fresh observation.
    // formal: no decision — Return the original fixed provider refusal.
    async fn verify_nonexecuting_recovery(
        &self,
        _request: &NonexecutingRecoveryVerification<RuntimeAdoptionRequest<F>>,
    ) -> Result<()> {
        Err(AdapterError::Rejected(
            "nonexecuting runtime recovery is unsupported".into(),
        ))
    }

    /// Final provider observation and suspension CAS under the same source proof.
    /// The caller must already have committed the empty-Agent quiescence receipt
    /// and a Suspend permit for the exact controller resource version.
    // formal: no decision — Return the original fixed provider refusal.
    async fn suspend_nonexecuting_recovery(
        &self,
        _request: &NonexecutingRecoveryVerification<RuntimeAdoptionRequest<F>>,
        _permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        Err(AdapterError::Rejected(
            "nonexecuting runtime suspension is unsupported".into(),
        ))
    }

    /// Read only. This evidence does not itself authorize process termination.
    async fn inspect_recovery(
        &self,
        request: &RuntimeRecoveryInspectionRequest<RuntimeHandle, RuntimeStatusRequest>,
    ) -> std::result::Result<RuntimeRecoveryInspection, RuntimeRecoveryInspectionError>;

    /// Execute/replay a durable recovery plan after admission. The provider must
    /// journal before effects and retain all original history and user files.
    async fn quiesce_recovery(
        &self,
        request: &RuntimeRecoveryQuiescenceRequest<RuntimeHandle, RuntimeStatusRequest>,
    ) -> Result<RuntimeRecoveryQuiescence>;
}
