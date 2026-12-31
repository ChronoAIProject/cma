//! MongoDB storage surfaces for retained Agent and Sandbox records.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod account_fence;
pub mod admission_retry;
pub mod agent_access_requests;
pub mod agent_admission_replay_source;
pub mod agent_admission_errors;
pub mod agent_capacity_recovery;
pub mod agent_commands;
pub mod agent_connection_observations;
pub mod agent_control_attempt;
pub mod agent_control_lineage;
pub mod agent_control_receipt;
pub mod agent_control_retry;
pub mod agent_restart_dispatch;
pub mod agent_restart_predecessor;
pub mod agent_restart_work;
pub mod agent_runtime_attachment;
pub mod agent_stop_evidence;
pub mod agent_failure_pacing;
pub mod agent_inspection_park;
pub mod agent_log_codec;
pub mod agent_log_reader_rules;
pub mod agent_log_segments;
pub mod agent_log_storage;
pub mod agent_observation_lease;
pub mod agent_observation_refresh_round;
pub mod agent_task_status;
pub mod agent_title_state;
pub mod agent_titles;
pub mod agent_tool_open_fence;
pub mod agent_tool_open_identity;
pub mod agent_worker_capacity;
pub mod agent_worker_store;
pub mod agent_worker_transaction;
pub mod agent_workspace_control;
pub mod binding_version;
pub mod cancel_output_revisions;
pub mod channel_storage_retention;
#[doc(hidden)]
pub mod checkpoint_part_layout;
pub mod checkpoint_storage;
pub mod cleanup_admission;
pub mod command_control_resources;
pub mod connection_recovery_activity;
pub mod conversation_capacity_prefix;
pub mod conversation_checkpoint_storage;
pub mod conversation_interrupt_timing;
pub mod conversation_pending_approvals;
pub mod conversation_receipt_replay;
pub mod conversation_reopen_fence;
pub mod conversation_terminal_text;
pub mod control_publication_error;
mod core_store;
pub mod create_rollback;
pub mod initial_worktree_claim;
pub mod child_writer_claim_diagnostics;
pub mod creation_evidence;
pub mod delete_publication;
pub mod legacy_finalization;
pub mod legacy_history;
pub mod legacy_reuse_lifecycle;
pub mod legacy_sandbox;
pub mod message_feedback;
pub mod operation_claims;
pub mod outbox_debt_state;
pub mod restart_acceptance_receipt;
pub mod restart_ready_custody;
pub mod retirement_archive;
pub mod rules;
pub mod sandbox_colors;
pub mod sandbox_storage;
pub mod sandbox_transaction_validation;
pub mod sandbox_transactions;
pub mod segment_indexed_capture;
pub mod segment_indexed_turn;
pub mod segment_output_page;
pub mod segment_response;
pub mod segment_response_advance;
pub mod segment_response_boundary;
pub mod segment_response_suffix;
pub mod segment_response_window;
pub mod segment_source_points;
pub mod stale_turns;
pub mod startup_open;
pub mod startup_open_rules;
pub mod suggestions;
pub mod task_audit;
pub mod title_retry;
pub mod transaction_barrier;
pub mod transaction_page;
pub mod transaction_terminal;
pub mod turn_timeout_discovery;
pub mod turn_timeout_publication;
pub mod turn_timeout_purge;
pub mod work_schema;
pub mod work_lease_renewal;
pub mod workspace_removal_child_finality;
pub mod workspace_worker_store;
pub mod worktrees;

pub use core_store::{CoreStore, AGENTS, AGENT_COMMANDS, AGENT_COMMAND_ORDERS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Version of core Agent Manager BSON records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DOCUMENT_SCHEMA_VERSION: i64 = 1;
