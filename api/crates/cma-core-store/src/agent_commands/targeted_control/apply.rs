//! The steps of one control on its transaction.

use cma_kit_mongo::signed;
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AdmittedTargetedControl, AgentCommand, CommandLedgerError,
            CommandReservation, CommandReservationResult, QueuedInterruptBinding,
            TargetedControlBinding, TargetedControlInspection, TargetedControlReservation,
        },
        lifecycle::MajorOpKind,
        Agent, AgentLogEntry, PendingAgentApprovals,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::{
    rules::{
        control_holds_runtime, control_keeps_source, missing_control, stop_deadline, stop_is_live,
        ControlMode, MissingControl, ObservedRevision, StopDeadline,
    },
    trace_rejection, ControlEffects, ControlReservation, ControlResult, CurrentControl,
};
use crate::{
    agent_commands::{
        records, targeted_control_fences,
        turn_cancel::{binding, TurnCancelEffects},
        turn_cancel_settlement::log_error,
        ApplyError,
    },
    agent_log_segments::ordinary,
    agent_log_storage::{
        complete_scan::{self, CompleteScanOptions, IntegrityFailurePolicy},
        scan_telemetry::ScanCaller,
    },
    CoreStore,
};

/// The message that a Stop makes room for, and the queued message it promotes.
type Pair<'a> = (
    Option<&'a CommandReservation>,
    Option<&'a QueuedInterruptBinding>,
);

impl CoreStore {
    // formal: core — Find the control of this key, or decide what a missing one means in this mode. | MongoDB driver and command ledger | Read the current resources first. An inspected refusal writes both fences, so that no older admission can commit beside it. | agent_commands::targeted_control::rules::missing_control
    pub(super) async fn apply_control(
        &self,
        effects: &impl ControlEffects,
        request: &TargetedControlReservation,
        mode: ControlMode,
        pair: Pair<'_>,
        session: &mut ClientSession,
    ) -> Result<ControlResult, ApplyError> {
        let (current, rows) = self
            .current_control(effects, request, session)
            .await
            .map_err(|error| trace_rejection(request, "current", error))?;
        if let Some(row) = rows.existing {
            let target = (&row, rows.response.as_ref());
            let promotes = pair.1.is_some();
            let existing = self
                .repeat_control(
                    effects,
                    request,
                    (mode, promotes),
                    target,
                    &current,
                    session,
                )
                .await?;
            return Ok((existing, None));
        }
        let seen = ObservedRevision {
            expected: request.command.expected_agent_revision,
            current: current.agent.revision,
            output_floor: current.output_floor,
            has_presentation: current.has_presentation,
        };
        let (answer, fenced) = match missing_control(mode, seen) {
            MissingControl::Missing { fenced } => (TargetedControlInspection::Missing, fenced),
            MissingControl::MissingAfterOutput { fenced } => {
                (TargetedControlInspection::MissingAfterOutputAdvance, fenced)
            }
            MissingControl::NeverAdmitted => {
                let (_, response) = response_row(rows.response)?;
                request.validate_source(&current.agent, &response)?;
                // This answer is returned only after the commit. Writing both
                // resources conflicts with any older admission in flight, and
                // the newer Agent revision rules out every later one.
                (TargetedControlInspection::NotAdmitted, true)
            }
            MissingControl::Reserve { output_advanced } => {
                let response = response_row(rows.response)?;
                return self
                    .admit_control(
                        effects,
                        request,
                        (&response, output_advanced),
                        pair,
                        &current.agent,
                        session,
                    )
                    .await;
            }
        };
        if fenced {
            self.fence_control(effects, request, &current, session)
                .await?;
        }
        Ok((answer, None))
    }

    // formal: core — Repeat the control of the same request with its original target. | Layer 2 control binding and MongoDB driver | Compare the kind of its source first, then the intent, the receipt and the response, and fence both resources last. Every refusal is passed forward. | agent_commands::targeted_control::rules::control_keeps_source
    async fn repeat_control(
        &self,
        effects: &impl ControlEffects,
        request: &TargetedControlReservation,
        (mode, promotes): (ControlMode, bool),
        (row, response): (&Document, Option<&Document>),
        current: &CurrentControl,
        session: &mut ClientSession,
    ) -> Result<TargetedControlInspection, ApplyError> {
        if !control_keeps_source(mode, promotes, row.contains_key("queued_interrupt")) {
            return Err(CommandLedgerError::IdempotencyConflict.into());
        }
        let existing = request.replay(records::read(row)?, binding(row)?)?;
        self.checked_cancel(effects, row, &existing.record, Some(&mut *session))
            .await?;
        let response = response
            .map(records::read)
            .transpose()?
            .ok_or(CommandLedgerError::Corrupt)?;
        existing
            .binding
            .validate_response(&existing.record, &response)?;
        self.fence_control(effects, request, current, session)
            .await?;
        Ok(TargetedControlInspection::Existing(Box::new(existing)))
    }

    /// The live target and its output advance are proved in this snapshot. The
    /// original revision stays in the targeted intent and its receipt.
    // formal: core — Reserve a new control of the live response with its fence and, for a Stop, its cancel receipt. | Layer 2 control binding and MongoDB driver | Check the response, the target, the runtime and the approval in this order, then reserve at the current revision of the Agent. Also decided by agent_commands::targeted_control::rules::stop_is_live. | agent_commands::targeted_control::rules::control_holds_runtime
    async fn admit_control(
        &self,
        effects: &impl ControlEffects,
        request: &TargetedControlReservation,
        ((row, response), output_advanced): (&(Document, AdmittedAgentCommand), bool),
        (replacement, queued): Pair<'_>,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<ControlResult, ApplyError> {
        self.checked_cancel(effects, row, response, Some(&mut *session))
            .await?;
        request
            .validate_target_with_output_advance(agent, response, output_advanced)
            .map_err(|error| trace_rejection(request, "target", error.into()))?;
        let stop = matches!(request.command.envelope.command, AgentCommand::Interrupt);
        let dispatch = response.work.dispatch.as_ref();
        let sent_to = dispatch.map(|dispatch| dispatch.runtime_generation);
        if !control_holds_runtime(stop, sent_to, agent.conversation.runtime_generation) {
            return Err(trace_rejection(
                request,
                "target_generation",
                CommandLedgerError::StaleClaim.into(),
            ));
        }
        if let AgentCommand::AnswerApproval { approval_id, .. } = &request.command.envelope.command
        {
            let pending = pending_approvals(effects, agent, approval_id, session).await?;
            request.validate_approval(&pending)?;
        }
        let (cancel_fence, response_fence) = targeted_control_fences::response(response, row)
            .map_err(|error| trace_rejection(request, "response_fence", error))?;
        let mut command = request.command.clone();
        command.expected_agent_revision = agent.revision;
        if stop {
            limit_stop(&mut command)?;
        }
        let replacement = replacement.map(|message| {
            let mut message = Box::new(message.clone());
            message.expected_agent_revision = agent.revision;
            message.admitted_at.clone_from(&command.admitted_at);
            message
        });
        let binding = request.binding_for(&command.envelope.command_id, response)?;
        let cancel = stop
            .then(|| cancel_receipt(response, &binding, cancel_fence, &command.queue_deadline))
            .transpose()?;
        // The reservation supplies the current policy and resource writes, the
        // queue order, the capacity, the admission audit and the command row.
        let control = ControlReservation {
            response_fence: &response_fence,
            binding: &binding,
            cancel: cancel.as_ref(),
            replacement: replacement.as_deref(),
            queued,
        };
        let (CommandReservationResult::Created(record), message) = effects
            .reserve_control(&command, control, session)
            .await
            .map_err(|error| trace_rejection(request, "command_reservation", error))?
        else {
            return Err(CommandLedgerError::IdempotencyConflict.into());
        };
        binding.validate_response(&record, response)?;
        let result = AdmittedTargetedControl {
            record: *record,
            binding,
        };
        let now = layer2_core::now_rfc3339();
        if !stop_is_live(stop, result.record.queue_expired(&now)) {
            return Err(CommandLedgerError::Conflict.into());
        }
        let result = TargetedControlInspection::Existing(Box::new(result));
        Ok((result, message))
    }
}

// formal: no decision — Decode the response; a missing one is unknown to the caller.
fn response_row(
    row: Option<Document>,
) -> Result<(Document, AdmittedAgentCommand), CommandLedgerError> {
    let row = row.ok_or(CommandLedgerError::NotFound)?;
    let response = records::read(&row)?;
    Ok((row, response))
}

/// Charge a Stop from this first reservation, after the check of its live
/// target. A repeated one keeps both times of the committed record.
// formal: core — Admit a Stop now, and end it at the earlier one of its own deadline and the limit of a turn. | Layer 2 clock and limits | Compare the times as the store writes them. | agent_commands::targeted_control::rules::stop_deadline
#[doc(hidden)]
pub fn limit_stop(command: &mut CommandReservation) -> Result<(), CommandLedgerError> {
    let admitted = std::time::SystemTime::now();
    command.admitted_at = layer2_core::rfc3339_at(admitted);
    let limit = layer2_core::rfc3339_at(admitted + MajorOpKind::Turn.hard_deadline());
    match stop_deadline(
        command.queue_deadline <= command.admitted_at,
        limit < command.queue_deadline,
    ) {
        StopDeadline::Passed => return Err(CommandLedgerError::Conflict),
        StopDeadline::Limit => command.queue_deadline = limit,
        StopDeadline::Requested => {}
    }
    Ok(())
}

// formal: no decision — Write the operation key, the fence, the turn and the runtime that the Stop may end.
#[doc(hidden)]
pub fn cancel_receipt(
    response: &AdmittedAgentCommand,
    binding: &TargetedControlBinding,
    fence: u64,
    deadline: &str,
) -> Result<Document, CommandLedgerError> {
    let dispatch = response
        .work
        .dispatch
        .as_ref()
        .ok_or(CommandLedgerError::Corrupt)?;
    let agent = response.receipt.envelope.agent_id.as_str();
    let operation = DeterministicKeyTree::new(agent, binding.command_id.as_str(), fence)
        .supervisor_operation_key("cancel_turn");
    let number = |value, name| signed(value, name).map_err(|_| CommandLedgerError::Corrupt);
    Ok(doc! {
        "op_key": operation.as_str(),
        "fence": number(fence, "cancel fence")?,
        "turn_sequence": number(dispatch.turn_sequence, "cancel turn")?,
        "runtime_generation": number(dispatch.runtime_generation, "cancel generation")?,
        "deadline": deadline,
    })
}

// formal: no decision — Read the one approval of a segmented log, or collect the open ones of a whole log, and keep the first error.
async fn pending_approvals<E: TurnCancelEffects>(
    effects: &E,
    agent: &Agent,
    approval_id: &str,
    session: &mut ClientSession,
) -> Result<Vec<AgentLogEntry>, ApplyError> {
    let found = ordinary::approval(effects.agent_logs(), agent, approval_id, session)
        .await
        .map_err(log_error)?;
    if let Some(entry) = found {
        return Ok(entry.into_iter().collect());
    }
    let mut pending = PendingAgentApprovals::default();
    complete_scan::complete(
        effects.agent_logs(),
        ScanCaller::CommandAdmission,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            pending.observe(&entry);
            Ok(())
        },
    )
    .await
    .map_err(log_error)?;
    Ok(pending.into_entries())
}
