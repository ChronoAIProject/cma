//! Shared interaction contracts. Authority is supplied by core authorization;
//! client content and metadata never establish an owner, actor, or grant.
//!
//! Admission envelopes belong in a separate ledger. Retained Agent aggregates
//! remain stable for ordinary commands. Continuation records require a reader
//! that understands their provenance and retained deferred attempts.

#[path = "admission_integrity.rs"]
mod admission;
#[cfg(feature = "test-support")]
pub use super::agent_runtime::reconnect_guard_for_test;
mod answer_context;
pub use answer_context::{
    admission_predecessor, answer_context_for_log, require_idle_predecessor, AnswerContext,
};
mod approval_origin;
pub use approval_origin::ApprovalOrigin;
mod authorization;
mod authorization_audit;
mod binding;
mod capabilities;
#[path = "command_policy.rs"]
mod command;
mod continuation;
pub(in crate::sandbox) mod continuation_retry;
#[doc(hidden)]
pub use continuation_retry::deferred_detail;
pub use continuation_retry::{DeferredCommandAttempt, SOURCE_DEFERRED_FAILURE};
mod event;
mod evidence;
pub(in crate::sandbox) mod execution_authority;
#[doc(hidden)]
pub use execution_authority::operation_error as resource_operation_error;
pub(in crate::sandbox) mod execution_dispatch;
#[doc(hidden)]
pub use execution_dispatch::{command_dispatch_guard, trigger_dispatch_guard};
#[path = "input_policy.rs"]
mod input;
mod interruption;
pub use interruption::*;
mod lane;
mod ledger;
mod outer_completion;
mod queued_cancellation;
mod queued_input;
mod queued_interrupt;
pub use queued_input::*;
pub use queued_interrupt::{
    AdmittedQueuedInterrupt, QueuedInterruptBinding, QueuedInterruptReservation,
    QueuedInterruptSubmission,
};
mod reconcile_pacing;
mod reservation_policy;
mod response_read;
mod revival_authority;
mod same_turn_progress;
#[doc(hidden)]
pub use same_turn_progress::normalize_retained_progress;
mod service;
mod status;
mod targeted_control;
pub(in crate::sandbox) mod trigger;
mod work;
pub use reconcile_pacing::{CommandReconcileHead, MAX_COMMAND_RECONCILE_HEADS};

pub use admission::{
    AdmissionIntegrity, AdmissionReceipt, AgentActor, AgentAuthorizationRevision,
    AgentCommandEnvelope, AgentCommandSource, AgentOwner, AgentResponseStatus, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX,
};
pub use authorization::{
    AgentCommandAdmissionAuthority, AgentCommandAuthorizer, CommandAuthorizationError,
    DeferredCommandError, DirectAuthorityConfirmation, DirectAuthorityCurrentCheck,
    DirectPersonalAuthority, PersonalCommandAdmissionAuthority, QueuedCommandAuthorization,
    ResourceCommandAuthorizationError,
};
pub use authorization_audit::{
    AgentCommandAuditStore, CommandAuthorizationAudit, CommandAuthorizationEffect,
};
pub use binding::bind_command_dispatch;
pub use capabilities::AgentInterfaceCapabilities;
pub use cma_conversation_types::sandbox::agent_io::{
    external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES,
};
pub use command::{AgentCommand, AgentCommandPolicy, AgentInputOrder};
pub use continuation::{
    CommandSourceGuard, ExternalEventContinuation, ExternalEventContinuationPolicy,
};
pub use event::{
    AgentEphemeralEvent, AgentEvent, AgentEventKind, AgentMessageRole, AGENT_IO_SCHEMA_VERSION,
};
pub use evidence::{CertifiedCommandSource, CommandEvidence};
pub use execution_authority::{CommandExecutionAuthorization, CommandExecutionFence};
#[doc(hidden)]
pub use input::into_text as agent_input_into_text;
pub use input::{AgentAttachmentReference, AgentContent, AgentInput, AgentInputPolicy};
mod preparation_diagnostics;
#[doc(hidden)]
pub use preparation_diagnostics::InterruptTiming;
pub use preparation_diagnostics::{
    command_access_error_kind, observe_command_preparation, InterruptBindReject,
    INTERRUPT_TIMING_TARGET,
};

pub use lane::{command_ready_for_claim, CommandLane};
pub use ledger::{
    command_key_digest, validate_command_reservation, AdmittedAgentCommand, CommandLedgerError,
    CommandReservation, CommandReservationResult, MAX_COMMAND_QUEUE_CAPACITY,
    MAX_COMMAND_REVIEW_PAGE,
};
#[doc(hidden)]
pub use outer_completion::clear_current_outer_completion_sealed;
pub use outer_completion::{
    current_outer_completion_needs_fallback, current_outer_operation_completion,
    scope_outer_operation_completion, OuterOperationCompletion,
};
#[doc(hidden)]
pub use queued_cancellation::validate_queued_source;
pub use queued_cancellation::{
    queued_cancellation_eligible, AdmittedQueuedCancellation, QueuedCancellationBinding,
    QueuedCancellationObservation, QueuedCancellationOutcome, QueuedCancellationReservation,
    QueuedCancellationStatusView, QueuedCancellationSubmission, QueuedCancellationTarget,
};
#[doc(hidden)]
pub use queued_interrupt::{active_for_queued_interrupt, priority_message};
pub use reservation_policy::validate_command_reservation_policy;
#[doc(hidden)]
pub use reservation_policy::{command_capability, COMMAND_QUEUE_LIFETIME};
pub use response_read::{AgentResponseReading, CommandOutputBinding, ReceiptSnapshotRead};
pub use revival_authority::CommandRevivalAuthorization;
pub use status::{CommandProjectionView, CommandReceiptView, CommandStatusView};
pub use targeted_control::{
    steerable, AdmittedTargetedControl, ControlRevisionPolicy, TargetedControlBinding,
    TargetedControlInspection, TargetedControlReservation, TargetedControlStatusView,
    TargetedControlSubmission, TargetedResponse,
};
pub use trigger::{
    is_bound_trigger_first, TriggerExecutionAuthorization, TriggerExecutionFence,
    TriggerExecutionProof, TriggerFirstMessageBinding,
};
pub use work::{
    CommandClaim, CommandClaimRequest, CommandDispatch, CommandFailure, CommandFailureCode,
    CommandLease, CommandObservation, CommandWorkState,
};

#[cfg(test)]
mod event_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod external_event_tests;
