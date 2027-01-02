//! MongoDB storage surfaces for retained Agent and Sandbox records.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod account_fence;
pub mod admission_retry;
pub mod agent_access_requests;
pub mod agent_capacity_recovery;
pub mod agent_commands;
pub mod agent_log_codec;
pub mod agent_log_reader_rules;
pub mod agent_log_reads;
pub mod agent_log_segment_reads;
pub mod agent_log_segments;
pub mod agent_log_storage;
pub mod agent_log_transcript;
pub mod agent_title_state;
pub mod agent_titles;
pub mod agent_tool_open_fence;
pub mod agent_tool_open_identity;
pub mod agent_worktree_recovery;
pub mod binding_version;
pub mod channel_storage_retention;
pub mod checkpoint_objects;
#[doc(hidden)]
pub mod checkpoint_part_layout;
pub mod checkpoint_storage;
pub mod checkpoint_tombstone;
pub mod child_writer_claim_diagnostics;
pub mod child_writer_claims;
pub mod cleanup_admission;
pub mod command_control_resources;
pub mod compared;
pub mod control_publication_error;
pub mod conversation_capacity_prefix;
pub mod conversation_checkpoint_storage;
pub mod conversation_interrupt_timing;
pub mod conversation_pending_approvals;
pub mod conversation_receipt_replay;
pub mod conversation_reopen_fence;
pub mod conversation_terminal_text;
mod core_store;
pub mod create_rollback;
pub mod creation_evidence;
pub mod creation_expiry;
pub mod creation_settlement;
pub mod creation_startup;
pub mod credit_standing;
pub mod current_publication_binding;
pub mod delete_publication;
pub mod home_backups;
pub mod initial_worktree_claim;
pub mod ledger_collection_progress;
pub mod legacy_finalization;
pub mod legacy_history;
pub mod legacy_reuse_lifecycle;
pub mod legacy_sandbox;
pub mod lifecycle_execution;
pub mod message_feedback;
pub mod notice_publication;
pub mod operation_claims;
pub mod operation_rules;
pub mod outbox_debt_state;
pub mod outbox_settlement_rules;
pub mod owner_hierarchy;
pub mod restart_acceptance_receipt;
pub mod restart_ready_custody;
pub mod restart_ready_finish;
pub mod retained_delete_selection;
pub mod retained_log_validation;
pub mod retained_provider_readback;
pub mod retained_revive_agents;
pub mod retirement_archive;
pub mod retirement_bulk_rules;
pub mod rules;
pub mod sandbox_colors;
pub mod sandbox_control_storage;
pub mod sandbox_custody_validation;
pub mod sandbox_storage;
pub mod sandbox_summary_projection;
pub mod sandbox_transaction_validation;
pub mod sandbox_transactions;
pub mod sealed_retirement_discovery;
pub mod segment_indexed_capture;
pub mod segment_indexed_turn;
pub mod segment_output_page;
pub mod segment_response;
pub mod segment_response_advance;
pub mod segment_response_boundary;
pub mod segment_response_suffix;
pub mod segment_response_window;
pub mod segment_source_points;
pub mod session_point;
pub mod snapshot_agent_projection;
pub mod snapshot_batch_page;
pub mod snapshot_batched_children;
pub mod snapshot_hierarchy;
pub mod snapshot_sandbox_read;
pub mod stale_turns;
pub mod startup_open;
pub mod startup_open_rules;
pub mod store_error_name;
mod stored_enum;
pub mod suggestions;
pub mod task_audit;
pub mod title_retry;
pub mod transaction_barrier;
pub mod transaction_page;
pub mod transaction_terminal;
pub mod turn_timeout_discovery;
pub mod turn_timeout_publication;
pub mod turn_timeout_purge;
pub mod work_claim_authority;
pub mod work_lease_parent;
pub mod work_lease_renewal;
pub mod work_lease_update;
pub mod work_publication;
pub mod work_schema;
pub mod workspace_admission;
pub mod workspace_admission_retry;
pub mod workspace_directory_tombstones;
pub mod workspace_effect_target;
pub mod workspace_numbered_renewal;
pub mod workspace_operation_custody;
pub mod workspace_orphan_deferral;
pub mod workspace_prepare_recovery;
pub mod workspace_publication_save;
pub mod workspace_removal_admission;
pub mod workspace_removal_cascade;
pub mod workspace_removal_child_finality;
pub mod workspace_removal_children;
pub mod workspace_removal_preparation;
pub mod workspace_revival;
pub mod workspace_worker_store;
pub mod workspaces;
pub mod worktrees;

pub use core_store::{CoreStore, AGENTS, AGENT_COMMANDS, AGENT_COMMAND_ORDERS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Version of core Agent Manager BSON records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DOCUMENT_SCHEMA_VERSION: i64 = 1;

pub mod agent_tool_open_admission;
pub mod checkpoint_publication_replay;

pub mod agent_tool_attachment_admission;
pub mod retirement_child_rules;

pub mod stored_value;

pub mod retained_agent_reads;
