//! Durable retained update plan and authenticated policy binding.

use layer3_adapter::RetainedStartupPolicyPredecessor;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimeTransitionRequest {
    pub sandbox_id: crate::SandboxId,
    pub owner: crate::SubjectId,
    pub expected_revision: u64,
    pub grant_id: String,
    pub policy_revision: u64,
    pub predecessor: RetainedStartupPolicyPredecessor,
    pub target_image: String,
    pub target_config_digest: String,
    pub journal_recovery: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimeTransition {
    pub request: RetainedRuntimeTransitionRequest,
    pub successor_generation: u64,
    pub operation_id: String,
}

/// Authenticated startup state credited to the exact bound replacement boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedRuntimePolicyBinding {
    pub observation: layer3_adapter::RuntimeStartupPolicyObservation,
}
