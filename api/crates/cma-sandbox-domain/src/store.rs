//! Shared retained Sandbox store types.

pub mod agent_control;
mod agent_control_records;
pub mod agent_publication;
pub mod agent_restart;
mod agent_work_claim;
pub mod agent_work_discovery;
mod connection_recovery;
pub mod consented_pause;
mod desktop_sessions;
mod error;
mod image_rotation;
mod memory;
pub mod missing_runtime_stop;
mod page_request;
mod pagination;
mod provenance_backfill;
pub mod retired_cleanup;
mod retired_cleanup_rules;
pub mod runtime_activity;
mod sandbox_events;
pub mod work_lease;
mod workspaces;
mod worktrees;

pub use agent_control_records::{AgentControlStoreError, AgentStopReason};
pub use agent_work_claim::{AgentWorkClaimDetail, AgentWorkClaimError};
pub use connection_recovery::AgentConnectionRecoveryCandidate;
pub use desktop_sessions::{DesktopSessionRequest, SandboxSessionStore};
pub use error::SandboxStoreError;
pub use image_rotation::{
    check_image_rotation_fields, validate_image_rotation_request, SandboxImageRotationRequest,
};
pub use memory::{
    sandbox_event_sequence,
    agent_belongs_to_owner, agent_occupies_worktree, bounded_events, sandbox_agent_row,
    check_direct_sandbox_admission, check_fresh_agent, check_record_creation, check_record_save,
    check_guarded_save, check_reserved_creation,
    check_retained_entry, history_fault_error, HistoryFault, RetainedStream,
    check_session_dimensions, check_session_lease, check_session_observation, check_session_open,
    check_session_stored, session_blocks_maintenance,
    event_is_after, maintenance_candidate, next_event_sequence, sandbox_name_reserved,
    session_survives_observation,
    store_page_key, store_parent_matches, workspace_name_occupied, worktree_name_occupied,
    lifecycle_retry_selection, lifecycle_retry_step, LifecycleRetryStep, MemoryAgentDeleteWitness,
    MemoryState,
};
pub use page_request::{Page, PageRequest, MAX_PAGE_SIZE};
pub use pagination::{check_store_page_limit, page, store_key_after_cursor, store_page_selection};
pub use provenance_backfill::{
    AgentProvenanceBackfillStore, ProvenanceBackfillOutcome, ProvenanceBackfillProgress,
};
pub use sandbox_events::SandboxEventStore;
pub use workspaces::WorkspaceStore;
pub use worktrees::WorktreeStore;
