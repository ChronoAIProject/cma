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
