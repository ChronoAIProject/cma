//! MongoDB storage surfaces for retained Agent and Sandbox records.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod admission_retry;
pub mod agent_access_requests;
pub mod agent_commands;
pub mod agent_log_codec;
pub mod agent_log_reader_rules;
pub mod agent_log_segments;
pub mod agent_log_storage;
pub mod agent_title_state;
pub mod agent_titles;
pub mod binding_version;
pub mod channel_storage_retention;
pub mod cleanup_admission;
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
pub mod legacy_finalization;
mod legacy_history;
pub mod legacy_reuse_lifecycle;
pub mod legacy_sandbox;
pub mod message_feedback;
pub mod operation_claims;
pub mod outbox_authority_storage;
pub mod outbox_claim_storage;
pub mod outbox_debt_state;
pub mod outbox_debt_storage;
pub mod outbox_debt_transaction;
pub mod outbox_effect_match;
pub mod outbox_watch_storage;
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
pub mod suggestions;
pub mod task_audit;
pub mod title_retry;
pub mod transaction_page;
pub mod transaction_terminal;
pub mod work_schema;
pub mod workspace_worker_store;
pub mod worktrees;

pub use core_store::{CoreStore, AGENTS, AGENT_COMMANDS, AGENT_COMMAND_ORDERS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Version of core Agent Manager BSON records.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DOCUMENT_SCHEMA_VERSION: i64 = 1;
