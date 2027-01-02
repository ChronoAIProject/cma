#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod activity;
mod activity_coverage;
pub mod activity_detail;
pub mod admission;
pub mod authz;
pub mod clock;
pub mod directory;
pub mod error;
pub mod ids;
pub mod operation;
pub mod operation_keys;
pub mod paging;
pub mod pressure;
pub mod pressure_service;
pub mod resource_access;
mod text;

pub use activity::{
    ActivityAction, ActivityChannel, ActivityId, ActivityOutcome, ActivityQuery, ActivityResult,
    ActivitySummary, ActivityTarget, ACTIVITY_OUTCOME_UNCONFIRMED, DEFAULT_ACTIVITY_LIMIT,
    MAX_ACTIVITY_LIMIT,
};
pub use activity_coverage::{ActivityPage, ActivityRetention};
pub use activity_detail::{ActivityDetail, DetailKey};
pub use authz::{Authorization, Caller, Capability};
pub use clock::{rfc3339_at, seconds_from_rfc3339};
pub use directory::{DirectoryQuery, PublicIdentity, RegisteredUser};
pub use error::CoreError;
pub use ids::{
    AgentId, AgentProfileId, LaunchId, SandboxId, SandboxProfileId, ServiceHandoffId, ServiceId,
    SkillId, SubjectId, WorkspaceId, WorkspaceProfileId, WorktreeId, DELETED_ACCOUNT_SUBJECT,
};
pub use operation::{OperationClaim, OperationReservation, StoreError};
pub use operation_keys::{
    ingress_payload_digest, pool_shard_id, sandbox_shard_id, CompensationDebtKind, DerivedOpKey,
    DeterministicKeyTree, OutboxStatus, SHARD_BUCKET_COUNT,
};
pub use paging::{Page, PageRequest, DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE};
pub use pressure::{
    CpuPressure, CpuPressurePolicy, CpuPressureSample, CpuPressureTransition,
    InvalidPressurePolicy, MemoryPressure, MemoryPressurePolicy, PressureSample,
    PressureTransition,
};
pub use pressure_service::{PressureEdges, PressureMonitor};
pub use text::{contains_control, nonblank, trimmed};

#[cfg(verus_keep_ghost)]
pub use text::{has_control, no_edge_whitespace};

#[doc(hidden)]
pub mod content_digest;

pub use content_digest::content_digest;
