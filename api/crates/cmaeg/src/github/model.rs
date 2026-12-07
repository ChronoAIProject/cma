use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::activity::{ActivityConsumer, ConsumerState};

#[derive(Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BindRequest {
    pub app_ref: String,
    pub installation_id: u64,
    /// Retained for legacy requests; static proofs no longer grant authority.
    #[schema(value_type = String, required = false)]
    pub proof_ref: Option<String>,
    #[schema(value_type = u64, required = false)]
    pub account_id: Option<u64>,
    #[schema(value_type = Vec<u64>, required = false, max_items = 256)]
    pub repository_ids: Option<Vec<u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub binding_id: String,
    pub app_ref: String,
    pub app_id: u64,
    pub installation_id: u64,
    pub account_id: u64,
    pub status: String,
    pub authority_revision: u64,
    pub verified_until: i64,
    pub verified_by: String,
    pub verification_ref: String,
    pub repository_ids: Vec<u64>,
    #[schema(required = false)]
    pub version: u64,
    #[schema(required = false)]
    pub requested_repository_ids: Vec<u64>,
    #[schema(required = false)]
    pub approved_repository_ids: Vec<u64>,
    #[schema(required = false)]
    pub excluded_repository_ids: Vec<u64>,
    pub approval: Option<BindingApproval>,
}

impl Binding {
    pub(super) fn scope(&self) -> cmaeg_github::BindingScope {
        cmaeg_github::BindingScope {
            app_id: self.app_id,
            account_id: self.account_id,
            status: self.status.clone(),
            authority_revision: self.authority_revision,
            version: self.version,
            repository_ids: self.repository_ids.clone(),
            requested_repository_ids: self.requested_repository_ids.clone(),
            approved_repository_ids: self.approved_repository_ids.clone(),
            excluded_repository_ids: self.excluded_repository_ids.clone(),
        }
    }

    pub(super) fn apply_scope(&mut self, scope: cmaeg_github::BindingScope) {
        self.status = scope.status;
        self.authority_revision = scope.authority_revision;
        self.version = scope.version;
        self.repository_ids = scope.repository_ids;
        self.requested_repository_ids = scope.requested_repository_ids;
        self.approved_repository_ids = scope.approved_repository_ids;
        self.excluded_repository_ids = scope.excluded_repository_ids;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BindingApproval {
    pub verified_by: String,
    pub evidence_ref: String,
    pub approved_at: i64,
    pub authority_revision: u64,
    pub repository_ids: Vec<u64>,
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyBindingRequest {
    pub expected_version: u64,
    pub evidence_ref: String,
    #[schema(max_items = 256)]
    pub repository_ids: Vec<u64>,
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub receipt_id: String,
    pub app_ref: String,
    pub installation_id: Option<u64>,
    pub delivery_id: String,
    pub repository_id: Option<u64>,
    pub event: String,
    pub action: Option<String>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub received_at: i64,
    pub raw_body_expires_at: i64,
    /// End of the bounded receipt and duplicate-detection window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_until: Option<i64>,
    pub body_sha256: String,
    pub task_ids: Vec<String>,
    pub authority_revision: u64,
    /// Per-channel durable dispatch progress. This is additive to the v1 receipt
    /// contract and is absent on retained lifecycle/ignored receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch: Option<Vec<DispatchProgress>>,
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchProgress {
    pub channel_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub task_id: String,
    pub status: String,
    pub response_id: Option<String>,
    pub channel_id: String,
    pub record_id: String,
    pub event_id: String,
    pub target_count: usize,
    pub accepted_at: i64,
    pub retained_until: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Retained v1 compatibility field; the gateway never interprets agent results.
    pub result: Option<TaskResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TaskResult {
    pub status: TaskResultStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskResultStatus {
    Succeeded,
    NoChange,
}

impl Task {
    pub(crate) fn status_for(consumers: &[ActivityConsumer]) -> &'static str {
        cmaeg_github::project_task_status(consumers.iter().map(|consumer| match consumer.state {
            ConsumerState::Received => cmaeg_github::TaskConsumerState::Received,
            ConsumerState::Queued => cmaeg_github::TaskConsumerState::Queued,
            ConsumerState::Dispatching => cmaeg_github::TaskConsumerState::Dispatching,
            ConsumerState::Accepted => cmaeg_github::TaskConsumerState::Accepted,
            ConsumerState::Produced => cmaeg_github::TaskConsumerState::Produced,
            ConsumerState::Completed => cmaeg_github::TaskConsumerState::Completed,
            ConsumerState::Refused => cmaeg_github::TaskConsumerState::Refused,
            ConsumerState::Failed => cmaeg_github::TaskConsumerState::Failed,
            ConsumerState::Unknown => cmaeg_github::TaskConsumerState::Unknown,
        }))
    }
}
