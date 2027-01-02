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
mod admission_service;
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
pub use continuation_retry::{DeferredCommandAttempt, SOURCE_DEFERRED_FAILURE};
#[doc(hidden)]
pub use continuation_retry::deferred_detail;
mod event;
mod evidence;
pub(in crate::sandbox) mod execution_authority;
#[doc(hidden)]
pub use execution_authority::operation_error as resource_operation_error;
pub(in crate::sandbox) mod execution_dispatch;
#[doc(hidden)]
pub use execution_dispatch::{command_dispatch_guard, trigger_dispatch_guard};
mod external_event_read_effects;
pub use external_event_read_effects::ExternalEventReadEffects;
#[path = "input_policy.rs"]
mod input;
mod interruption;
mod retained_input_effects;
pub use retained_input_effects::RetainedInputEffects;
pub use interruption::*;
mod lane;
mod ledger;
mod ledger_store;
mod outer_completion;
mod queued_cancellation;
mod queued_input;
mod queued_interrupt;
pub use queued_input::*;
pub use queued_interrupt::{
    AdmittedQueuedInterrupt, QueuedInterruptBinding, QueuedInterruptReservation,
    QueuedInterruptSubmission,
};
mod command_review;
mod message_replay_binding;
mod reconcile_pacing;
mod replay_binding_effects;
pub use replay_binding_effects::ReplayBindingEffects;
mod reservation_policy;
mod response_read;
mod revival_authority;
mod service;
mod status_effects;
mod status_view;
pub use command_review::{CommandReview, MAX_COMMAND_REVIEW_PAGE};
mod targeted_control;
pub(in crate::sandbox) mod trigger;
mod work;
mod worker;
mod worker_discovery;
mod worker_funding;
pub mod worker_renew_plan;
mod worker_store;
pub use reconcile_pacing::{CommandReconcileHead, MAX_COMMAND_RECONCILE_HEADS};
pub use worker_discovery::{CommandDiscovery, InterruptPickup, ScheduledAgentCommand};

pub use admission::{
    AdmissionIntegrity, AdmissionReceipt, AgentActor, AgentAuthorizationRevision,
    AgentCommandEnvelope, AgentCommandSource, AgentOwner, AgentResponseStatus, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX,
};
pub use admission_service::{
    AgentCommandService, CommandAdmissionError, CommandSubmission, CommandSubmissionSource,
    DirectPersonalAdmission, DirectPersonalRequest,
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
pub use input::{AgentAttachmentReference, AgentContent, AgentInput, AgentInputPolicy};
#[doc(hidden)]
pub use input::into_text as agent_input_into_text;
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
};
pub use ledger_store::{
    AgentCommandStore, DirectPersonalCommandOutcome, DirectPersonalCommandRequest,
    ReceiptSnapshotRead,
};
pub use outer_completion::{
    current_outer_completion_needs_fallback, current_outer_operation_completion,
    scope_outer_operation_completion, OuterOperationCompletion,
};
pub use queued_cancellation::{
    QueuedCancellationReadEffects, QueuedCancellationWriteEffects, queued_cancellation_eligible, AdmittedQueuedCancellation, QueuedCancellationBinding,
    QueuedCancellationError, QueuedCancellationObservation, QueuedCancellationOutcome,
    QueuedCancellationReservation, QueuedCancellationStatusView, QueuedCancellationSubmission,
    QueuedCancellationTarget,
};
pub use reservation_policy::validate_command_reservation_policy;
pub use response_read::{AgentResponseReading, CommandOutputBinding, ObservedResponseReadError};
pub use revival_authority::CommandRevivalAuthorization;
pub use status_effects::CommandStatusEffects;
pub use status_view::{CommandProjectionView, CommandReceiptView, CommandStatusView};
pub use targeted_control::{
    steerable, AdmittedTargetedControl, ControlRevisionPolicy, ResponseControlObservation,
    ResponseControlRuntimeSupport, TargetedControlBinding, TargetedControlError,
    TargetedControlInspection, TargetedControlReceiptEffects, TargetedControlReservation, TargetedControlStatusView,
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
pub use worker::{
    AgentCommandExecution, AgentCommandWorker, CommandAttempt, CommandPreparationError,
    CommandReadiness,
};
pub use worker_store::{finish_command_work_page, AgentCommandWorkerStore};

#[cfg(test)]
mod event_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod external_event_tests;
