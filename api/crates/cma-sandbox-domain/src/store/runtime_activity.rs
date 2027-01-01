//! Bounded content-free activity observations; observation never admits maintenance.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::SandboxStoreError;
use cma_types::SandboxId;

mod capture_status;
pub mod evidence;
pub(crate) mod order;
mod proof;
pub mod rows;
mod source;
mod vector;
mod vector_rules;
mod window;
pub use capture_status::{capture_agent_active, capture_sandbox_active, capture_workspace_active};
pub use order::{
    activity_ids_ordered, activity_row_available, activity_row_count_allowed, RUNTIME_ACTIVITY_MAX_ROWS,
    capture_log_count_matches,
};
pub use source::{
    activity_source_qualified, activity_watermark_preserved, valid_activity_header,
    valid_activity_identity, valid_activity_source_context, valid_activity_source_name,
    RuntimeActivityCoverage, RuntimeActivityDesktop, RuntimeActivitySourceContext,
};
pub use vector::{RuntimeActivityRecord, RuntimeActivityVector};
pub use vector_rules::{
    activity_agent_member, activity_log_matches, activity_row_identity_valid, activity_sandbox_row_matches,
    valid_activity_row_metadata,
};
pub use vector_rules::{
    activity_rows_match, activity_sequence_matches, ActivityCounterValues, ActivityRowObservation,
    RuntimeActivityCounter,
};
pub use window::{
    activity_window_is_current, capture_lease_active, capture_watermark_seconds,
    valid_capture_interval, RuntimeActivityStamp, RUNTIME_ACTIVITY_MAX_AGE_MS,
    RUNTIME_ACTIVITY_QUIET_MS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeActivityWatermark {
    pub seconds: u32,
    pub increment: u32,
}

#[derive(Clone, Debug, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeActivitySnapshot {
    pub source: RuntimeActivitySourceContext,
    pub capture_started_at_ms: i64,
    pub capture_completed_at_ms: i64,
    pub watermark: RuntimeActivityWatermark,
    pub storage_incarnation: String,
    pub desktop: RuntimeActivityDesktop,
    pub vector: RuntimeActivityVector,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeActivityProof {
    pub schema_version: u32,
    pub initial: RuntimeActivitySnapshot,
    pub final_observation: RuntimeActivitySnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeActivityUnknownReason {
    UnqualifiedSource,
    UnsupportedContext,
    MissingWatermark,
    MalformedAuthority,
    IncompleteCoverage,
    CardinalityExceeded,
    SourceChanged,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeActivityObservation {
    Snapshot(Box<RuntimeActivitySnapshot>),
    Unknown(RuntimeActivityUnknownReason),
}

#[async_trait]
pub trait SandboxRuntimeActivityObservationStore: Send + Sync {
    async fn observe_runtime_activity(
        &self,
        sandbox_id: &SandboxId,
        context: &RuntimeActivitySourceContext,
    ) -> Result<RuntimeActivityObservation, SandboxStoreError>;
}

// formal: no decision — Construct the fixed refusal.
pub(super) fn invalid() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("runtime activity coverage is incomplete or changed")
}

#[cfg(test)]
mod tests;
