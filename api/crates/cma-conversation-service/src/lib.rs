//! Admission-side preparation and execution of retained Agent commands.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

mod agent_io;
pub use agent_io::queued_cancellation_observation::QueuedCancellationReader;
pub use agent_io::queued_cancellation_submit::QueuedCancellationWriter;
pub use agent_io::targeted_control_receipt::TargetedControlReceiptReader;
#[doc(hidden)]
pub mod receipt_rules;
#[doc(hidden)]
pub mod queued_cancellation_read_rules;
pub use agent_io::status::CommandStatusReader;
#[doc(hidden)]
pub mod command_status_rules;
pub use agent_io::replay_binding::ReplayBindingReader;
#[doc(hidden)]
pub mod replay_identity;
pub use agent_io::retained_input::RetainedInputReader;
pub use agent_io::external_event_read::{ExternalContextObservation, ExternalEventReader};
#[doc(hidden)]
pub mod external_event_diagnostic_policy;
#[doc(hidden)]
pub mod external_event_read_policy;
mod agent_managed_context;
pub mod agent_observation;
mod agent_operation_dispatch;
mod agent_operation_queue;
mod agent_operation_service;
#[cfg(test)]
mod agent_operation_tests;
mod agent_operation_settlement;
mod agent_preferences;
#[cfg(test)]
mod agent_reads_tests;
#[cfg(test)]
mod observer_read_tests;
mod agent_settings;
mod agent_settings_recovery;
mod first_message_dispatch;
mod first_message_service;

pub use first_message_service::FirstMessageDispatchOutcome;

pub use agent_operation_service::{
    AgentMessageOutcome, AgentOperationReceipt, AgentOperationService, AgentOperationStore,
};

use cma_sandbox_domain::agent_operation_error::{AgentOperationError, AgentRuntimeError};
use layer2_core::sandbox::{
    Agent, AgentApprovalDecision, AgentLogEntry, AgentLogKind,
    AgentOperationFailure, AgentOperationIntent, AgentOperationRecord,
    AgentRuntimeInputSender, AgentRuntimeTarget, AgentSettings, AgentStatus,
    FirstMessageFailure, FirstMessagePurpose, FirstMessageRecord,
    QueuedAgentMessage, Sandbox, TypedFailure, MAX_AGENT_MESSAGE_BYTES, MAX_QUEUED_AGENT_MESSAGES,
};

#[doc(hidden)]
pub mod body_intake;
#[doc(hidden)]
pub mod capacity;
#[doc(hidden)]
pub mod call_failure;
mod command_entry;
mod execution;
#[doc(hidden)]
pub mod resource_participant_route;
pub mod resource_participants;
#[doc(hidden)]
pub mod execution_policy;
#[doc(hidden)]
pub mod failure_policy;
#[doc(hidden)]
pub mod file_identity;
#[doc(hidden)]
pub mod file_read;
#[doc(hidden)]
pub mod file_write;
#[doc(hidden)]
pub mod forward;
#[doc(hidden)]
pub mod handoff_recovery;
#[doc(hidden)]
pub mod ingress;
pub mod media_continuations;
#[doc(hidden)]
pub mod observation_admission;
#[doc(hidden)]
pub mod observation_trace;
#[doc(hidden)]
pub mod observation_control;
pub mod observation_custody_policy;
pub mod observation_route_policy;
#[doc(hidden)]
pub mod observation_query_policy;
pub mod relay_observation;
pub mod relay_maintenance;
pub mod relay_maintenance_policy;
#[doc(hidden)]
pub mod ownership;
/// Authority and staging for live attachments.
pub mod live_authority;
#[doc(hidden)]
pub mod live_publication;
/// Recovery of an exact live attachment and its pending command demand.
pub mod live_budget_stop;
pub mod live_budget_stop_policy;
pub mod live_recovery;
#[doc(hidden)]
pub mod live_recovery_selection;
#[doc(hidden)]
pub mod missing_recovery;
mod preparation;
mod production;
#[doc(hidden)]
pub mod provider_tool_policy;
#[doc(hidden)]
pub mod provider_tool_relay;
#[doc(hidden)]
pub mod public_streams;
#[doc(hidden)]
pub mod queued_cancellation;
#[doc(hidden)]
pub mod relay_control;
#[doc(hidden)]
pub mod relay_capacity;
pub mod readiness;
mod reconcile_retry;
mod reconcile_schedule;
#[doc(hidden)]
pub mod sandbox_control_scheduler;
pub mod sandbox_scheduler_rules;
pub mod scheduler_pickup;
pub mod suggestion_generation;
pub mod title_service;

#[doc(hidden)]
pub mod first_message;
#[doc(hidden)]
pub mod operation_parent;
#[doc(hidden)]
pub mod linear_input;
#[doc(hidden)]
pub mod claimed_service_rules;
#[doc(hidden)]
pub mod managed_refresh;
#[doc(hidden)]
pub mod operation_commit;
#[doc(hidden)]
pub mod operation_outcome;
#[doc(hidden)]
pub mod operation_funding;
#[doc(hidden)]
pub mod operation_authority;
#[doc(hidden)]
pub mod operation_admission;
#[doc(hidden)]
pub mod operation_prewrite;
#[doc(hidden)]
pub mod operation_queue;
#[doc(hidden)]
pub mod settings_replay;

#[doc(hidden)]
pub use command_entry::{command_entry, CommandEntry};
pub use execution::ResourceCommandExecution;
pub use production::ProductionCommandDependencies;
pub use reconcile_retry::{
    confirmed_fold_is_fresh, retry_after_invalidation, successful_fold_plan,
    RetryAfterInvalidation, SuccessfulFoldPlan, MAX_DEFERRED,
};
pub use reconcile_schedule::{ReconcileSchedule, RECONCILE_AUDIT_INTERVAL};

#[doc(hidden)]
pub mod service_skill;

/// Wire receipt and retry timing for prepared relay.
pub mod prepared_relay;
/// PreparedBuffer receipt handoff.
pub mod prepared_wake;
/// PreparedBuffer handoff and bucket selection.
pub mod prepared_wake_policy;
/// Local and outbound runtime update wake handoff.
pub mod runtime_update_wake;
/// Owner-routed runtime update wake admission.
pub mod runtime_update_wake_policy;
/// Queue and cooldown for a reconciliation wake.
pub mod reconcile_wake;
/// Receiver selection for a queued reconciliation wake.
pub mod reconcile_wake_policy;
/// Admission of a bounded inbound wake request.
pub mod poke_inbound;
/// Target and peer checks for a received poke.
pub mod poke_inbound_policy;
/// Wire hint and bounded queue for a shared poke.
pub mod poke_outbound;
/// Admission and routing of an outbound poke.
pub mod poke_outbound_policy;

/// Diagnostic labels for the relay recovery status.
pub mod relay_diagnostic_policy;

/// Opaque relay diagnostics and refusal labels.
pub mod relay_diagnostics;

/// Admission and exact refusal codes for public relay access.
pub mod relay_public_access_policy;

/// Serving resource authorization for public relay operations.
pub mod relay_public_access;

/// Exact Agent scope, HTTP reply and frame intake for the live relay.
pub mod relay_live;
pub mod conversation_live_attachment;
#[doc(hidden)]
pub mod live_attachment_rules;
pub mod relay_live_policy;

pub mod agent_command_scheduler;
pub mod agent_schedule_rules;

pub mod agent_log_fleet;
pub mod agent_log_fleet_policy;

pub mod agent_log_preparation;
pub mod cohort_preparation_rules;

pub mod live_agent_registry;
pub mod live_output_recorder;
pub mod output_receipt_rules;
pub mod live_registry_rules;

pub mod resource_effect_reconciliation;
pub mod resource_effect_rules;
pub mod effect_intent_identity;

pub mod resource_revocation;
pub mod revocation_rules;

pub mod relay_authentication;
pub mod relay_auth_rules;

pub mod relay_http;
pub mod relay_http_rules;
pub mod relay_http_admission;

pub mod relay_assembly;
pub mod relay_assembly_rules;

pub mod browser_control_rules;
pub mod browser_observation_rules;
pub mod environment_rules;
#[doc(hidden)]
pub mod environment_release_rules;
pub mod browser_control;
pub mod browser_observation;
pub mod browser_service;
pub mod environment_service;
mod environment_observation;
#[cfg(test)]
mod environment_service_tests;

pub mod file_rename;
pub mod file_rename_rules;

pub mod outbound_wake_admission;

#[doc(hidden)]
pub mod observation_batch_rules;
#[doc(hidden)]
pub mod observation_cache_admission_rules;
pub mod observation_generation_rules;
#[doc(hidden)]
pub mod observation_command_rules;
#[doc(hidden)]
pub mod observation_refresh_rules;
#[doc(hidden)]
pub mod observation_release_rules;
#[doc(hidden)]
pub mod observation_renewal_rules;
#[doc(hidden)]
pub mod observation_subscription_rules;
