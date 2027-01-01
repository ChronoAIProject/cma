//! Admit one control of a running message: a Stop, a steer or an answer to an approval.

use std::future::Future;

use cma_kit_mongo::transactions::{is_confirmed_body_retry, is_duplicate_key, is_transient};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_io::{
            validate_command_reservation_policy, AdmittedAgentCommand, AdmittedTargetedControl,
            CommandLedgerError, CommandReservation, CommandReservationResult,
            QueuedInterruptBinding, TargetedControlBinding, TargetedControlInspection,
            TargetedControlReservation,
        },
        Agent, Sandbox,
    },
};
use mongodb::{
    bson::Document,
    error::{ErrorKind, WriteFailure},
    ClientSession,
};
use tokio::time::Instant;

use super::{
    queued_cancellation::QueuedInputEffects,
    targeted_control_fences::{self, revision_mode, rules::output_fence, ResourceWriteError},
    turn_cancel::TurnCancelEffects,
    ApplyError,
};
use crate::{
    command_control_resources::{self, Collections, TargetRows},
    sandbox_storage::agent_records::read_agent,
    transaction_terminal::{
        guarded::{GuardedSession, GuardedTerminal as _},
        publication::{
            commit_transaction, start_read_first_transaction, start_transaction, CommitOutcome,
        },
    },
    work_schema::envelope::query,
    CoreStore,
};

mod apply;
#[doc(hidden)]
pub mod rules;

#[doc(hidden)]
pub use apply::{cancel_receipt, limit_stop};
pub use rules::ControlMode;
use rules::{control_start, next_control, stop_is_live, ControlEnd, ControlStart, NextControl};

/// The attempts of one admission inside its deadlines.
pub trait ControlAttempts: Send {
    /// Wait for the next attempt; `false` reports that the time is over.
    fn next(&mut self) -> impl Future<Output = bool> + Send + '_;

    fn deadline(&self) -> Instant;
}

/// The rows that a control writes beside its own command.
pub struct ControlReservation<'a> {
    pub response_fence: &'a Document,
    pub binding: &'a TargetedControlBinding,
    pub cancel: Option<&'a Document>,
    pub replacement: Option<&'a CommandReservation>,
    pub queued: Option<&'a QueuedInterruptBinding>,
}

/// Steps of a control whose owners are outside this crate. Every one with a
/// session runs on the caller's transaction.
pub trait ControlEffects: QueuedInputEffects + TurnCancelEffects {
    type Attempts: ControlAttempts;
    /// The turn of this process among its own writers of one Agent.
    type Writer: Send;

    fn control_attempts(&self, request: &TargetedControlReservation) -> Self::Attempts;

    /// `None` reports that the deadline passed before the turn came.
    fn control_writer<'a>(
        &'a self,
        agent: &'a AgentId,
        deadline: Instant,
    ) -> impl Future<Output = Option<Self::Writer>> + Send + 'a;

    /// The first revision from which only output has changed the Agent.
    fn text_floor(&self, row: &Document, agent: &Agent, turn: u64) -> Option<u64>;

    /// The same for what the turn presented.
    fn presentation_floor(&self, row: &Document, agent: &Agent, turn: u64) -> Option<u64>;

    /// The filter that matches exactly this observed Agent row.
    fn agent_fence_filter(
        &self,
        agent: &Agent,
        row: &Document,
    ) -> Result<Document, CommandLedgerError>;

    /// Reserve the command with its rows under the current policy, queue and capacity.
    fn reserve_control<'a>(
        &'a self,
        command: &'a CommandReservation,
        control: ControlReservation<'a>,
        session: &'a mut ClientSession,
    ) -> impl Future<
        Output = Result<(CommandReservationResult, Option<Box<AdmittedAgentCommand>>), ApplyError>,
    > + Send
           + 'a;
}

/// The Agent, its parent and the output evidence of one control's snapshot.
struct CurrentControl {
    agent: Agent,
    row: Document,
    parent: Sandbox,
    output_floor: Option<u64>,
    has_presentation: bool,
}

type ControlResult = (TargetedControlInspection, Option<Box<AdmittedAgentCommand>>);

/// The control that an answer carries; every other answer has none.
// formal: no decision — Unwrap the found or reserved control.
pub fn existing_control(answer: TargetedControlInspection) -> Option<AdmittedTargetedControl> {
    match answer {
        TargetedControlInspection::Existing(control) => Some(*control),
        TargetedControlInspection::Missing
        | TargetedControlInspection::MissingAfterOutputAdvance
        | TargetedControlInspection::NotAdmitted => None,
    }
}

/// Check the actual capped deadline after the last fresh write. An already
/// committed receipt is recoverable regardless of how long ago it expired.
// formal: core — Refuse a Stop that expired while it was reserved. | Layer 2 command work | Compare the deadline of the record with the current time. | agent_commands::targeted_control::rules::stop_is_live
pub fn require_live_cancel(record: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
    if stop_is_live(true, record.queue_expired(&layer2_core::now_rfc3339())) {
        Ok(())
    } else {
        Err(CommandLedgerError::Conflict)
    }
}

impl CoreStore {
    /// Reserve a control together with another command without committing
    /// either half alone. All target, authority and resource fences apply.
    // formal: no decision — Reserve on the caller's transaction; an answer without the control is corruption.
    pub async fn reserve_control_in_session(
        &self,
        effects: &impl ControlEffects,
        request: &TargetedControlReservation,
        replacement: Option<&CommandReservation>,
        queued: Option<&QueuedInterruptBinding>,
        session: &mut ClientSession,
    ) -> Result<(AdmittedTargetedControl, Option<Box<AdmittedAgentCommand>>), ApplyError> {
        let pair = (replacement, queued);
        match self
            .apply_control(effects, request, ControlMode::Reserve, pair, session)
            .await?
        {
            (TargetedControlInspection::Existing(control), message) => Ok((*control, message)),
            _ => Err(CommandLedgerError::Corrupt.into()),
        }
    }

    /// Look a control up, reserve it, or inspect whether it can still be admitted.
    // formal: core — Run one control in its own transaction, and start again only after an attempt that certainly wrote nothing. | MongoDB driver and command ledger | Require the caller's authority before the wait for local writers, before the transaction and before its commit. A refusal is passed forward after the abort, and an answer is given only after the commit. Also decided by agent_commands::targeted_control::rules::control_start. | agent_commands::targeted_control::rules::next_control
    pub async fn targeted_control(
        &self,
        effects: &impl ControlEffects,
        request: TargetedControlReservation,
        mode: ControlMode,
    ) -> Result<TargetedControlInspection, CommandLedgerError> {
        request.validate()?;
        let mut attempts = effects.control_attempts(&request);
        let mut attempt = 0_u32;
        while attempts.next().await {
            attempt = attempt.saturating_add(1);
            request.command.require_current_authority()?;
            // Local Agent writers already use this scheduler. Waiting here keeps
            // the control from repeatedly losing the same document lock, and
            // the deadlines of authority and retry still hold.
            let agent = &request.command.envelope.agent_id;
            let Some(_writer) = effects.control_writer(agent, attempts.deadline()).await else {
                break;
            };
            request.command.require_current_authority()?;
            let mut session = self
                .command_rows()
                .client()
                .start_session()
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            match control_start(request.command.binding.is_some()) {
                ControlStart::WriteFirst => start_transaction(&mut session).await,
                ControlStart::ReadFirst => start_read_first_transaction(&mut session).await,
            }
            .map_err(|_| CommandLedgerError::Unavailable)?;
            let mut session = GuardedSession::new(session, true);
            let applied = self
                .apply_control(effects, &request, mode, (None, None), &mut session)
                .await;
            let result = match applied {
                Ok((result, _)) => result,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    session.disarm();
                    let error = match error {
                        ApplyError::Driver(error) => error,
                        ApplyError::Domain(error) => {
                            record_outcome("other_refused", attempt);
                            return Err(error);
                        }
                    };
                    let certainly_aborted = is_confirmed_body_retry(&error);
                    match next_control(ControlEnd::Driver { certainly_aborted }) {
                        NextControl::Again => {
                            trace_retry(&request, mode, attempt, &error);
                            continue;
                        }
                        NextControl::Unavailable => {
                            record_outcome("other_refused", attempt);
                            return Err(CommandLedgerError::Unavailable);
                        }
                    }
                }
            };
            if let Err(error) = request.command.require_current_authority() {
                let _ = session.abort_guarded().await;
                session.disarm();
                record_outcome("other_refused", attempt);
                return Err(error);
            }
            let mut session = session.disarm();
            let (end, outcome) = match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    record_outcome(committed_outcome(&result), attempt);
                    return Ok(result);
                }
                CommitOutcome::Retry(error) => {
                    trace_rejection(&request, "commit", ApplyError::Driver(error));
                    (ControlEnd::CommitAborted, "commit_aborted")
                }
                // The same key recovers the command with its target even after
                // the original response completes.
                CommitOutcome::Unknown(_) => (ControlEnd::CommitUncertain, "commit_unknown"),
                CommitOutcome::Failed(_) => (ControlEnd::CommitUncertain, "commit_failed"),
            };
            match next_control(end) {
                NextControl::Again => {}
                NextControl::Unavailable => {
                    record_outcome(outcome, attempt);
                    return Err(CommandLedgerError::Unavailable);
                }
            }
        }
        tracing::warn!(
            agent_id = %request.command.envelope.agent_id,
            response_id = %request.target.response_id,
            ?mode,
            "response control transaction retries exhausted"
        );
        record_outcome("conflict_exhausted", attempt);
        // A busy store leaves the exact intent recoverable. Only an expired
        // authority deadline or a domain refusal should become a conflict.
        request.command.require_current_authority()?;
        Err(CommandLedgerError::ControlBusy)
    }

    // formal: core — Read the Agent with its parent, policy and both command rows, and check the caller's observation against the retained output. | MongoDB driver and Layer 2 | Fence the conversation first. Identity and revision are refused before the policy. | agent_commands::targeted_control_fences::rules::output_fence
    async fn current_control(
        &self,
        effects: &impl ControlEffects,
        request: &TargetedControlReservation,
        session: &mut ClientSession,
    ) -> Result<(CurrentControl, TargetRows), ApplyError> {
        effects
            .conversation_authority(request.command.binding.as_ref(), session)
            .await?;
        let (agents, commands, sandboxes) = (self.agents(), self.command_rows(), self.sandboxes());
        let (row, agent, parent, policy, rows) = command_control_resources::read(
            Collections {
                agents: &agents,
                sandboxes: sandboxes.name(),
                policies: effects.policy_collection(),
                commands: commands.name(),
            },
            &request.command.envelope.agent_id,
            Some(request),
            session,
            |row| {
                read_agent(row, effects.agent_row_repairs())
                    .map_err(|_| CommandLedgerError::Corrupt)
            },
            |row| effects.read_sandbox(row),
        )
        .await?;
        let turn = request.target.turn_sequence;
        let text = request
            .permits_observed_output_advance()
            .then(|| effects.text_floor(&row, &agent, turn))
            .flatten();
        let presentation = request
            .permits_cancel_output_advance()
            .then(|| effects.presentation_floor(&row, &agent, turn))
            .flatten();
        let observed = output_fence(
            revision_mode(request.revision_policy),
            text,
            presentation,
            request.observed_agent_revision,
            agent.revision,
        );
        request.validate_current_with_output_advance(&agent, &parent, observed.observed_advance)?;
        let policy = policy
            .as_ref()
            .map(|row| effects.read_policy(row))
            .transpose()?;
        validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
        let current = CurrentControl {
            agent,
            row,
            parent,
            output_floor: observed.fresh_floor,
            has_presentation: observed.has_presentation,
        };
        Ok((current, rows))
    }

    // formal: no decision — Supply the observed Agent, its parent and the work filter to the two resource fences, and name the one that refused.
    async fn fence_control(
        &self,
        effects: &impl ControlEffects,
        request: &TargetedControlReservation,
        current: &CurrentControl,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let filter = effects
            .agent_fence_filter(&current.agent, &current.row)
            .map_err(ApplyError::Domain);
        targeted_control_fences::resources(
            &self.agents(),
            &self.sandboxes(),
            filter,
            &current.agent.created_at,
            &current.parent,
            session,
            query,
        )
        .await
        .map_err(|error| match error {
            ResourceWriteError::Agent(error) => trace_rejection(request, "resources_agent", error),
            ResourceWriteError::Sandbox(error) => {
                trace_rejection(request, "resources_parent", error)
            }
            ResourceWriteError::SandboxRevision => CommandLedgerError::Corrupt.into(),
        })
    }
}

// formal: no decision — Name a committed answer for the counter.
fn committed_outcome(result: &TargetedControlInspection) -> &'static str {
    match result {
        TargetedControlInspection::NotAdmitted => "not_admitted",
        TargetedControlInspection::Existing(_)
        | TargetedControlInspection::Missing
        | TargetedControlInspection::MissingAfterOutputAdvance => "committed",
    }
}

// formal: no decision — Count one admission and its attempts.
fn record_outcome(outcome: &'static str, attempts: u32) {
    metrics::counter!("cma_agent_control_admission_total", "outcome" => outcome).increment(1);
    metrics::histogram!("cma_agent_control_admission_attempts").record(attempts as f64);
}

// formal: no decision — Log an attempt that is tried again.
fn trace_retry(
    request: &TargetedControlReservation,
    mode: ControlMode,
    attempt: u32,
    error: &mongodb::error::Error,
) {
    tracing::warn!(
        agent_id = %request.command.envelope.agent_id,
        response_id = %request.target.response_id,
        ?mode, attempt,
        transient = is_transient(error),
        duplicate_key = is_duplicate_key(error),
        database_code = database_code(error),
        "response control transaction retry"
    );
}

// formal: no decision — Log a refusal with its stage and return it unchanged.
fn trace_rejection(
    request: &TargetedControlReservation,
    stage: &'static str,
    error: ApplyError,
) -> ApplyError {
    match &error {
        ApplyError::Domain(reason) => tracing::warn!(
            agent_id = %request.command.envelope.agent_id,
            response_id = %request.target.response_id,
            expected_agent_revision = request.command.expected_agent_revision,
            observed_agent_revision = request.observed_agent_revision,
            stage,
            code = reason.code(),
            "response control admission refused"
        ),
        ApplyError::Driver(reason) => tracing::warn!(
            agent_id = %request.command.envelope.agent_id,
            response_id = %request.target.response_id,
            expected_agent_revision = request.command.expected_agent_revision,
            observed_agent_revision = request.observed_agent_revision,
            stage,
            transient = is_transient(reason),
            duplicate_key = is_duplicate_key(reason),
            database_code = database_code(reason),
            "response control admission database failure"
        ),
    }
    error
}

// formal: no decision — Read the server's error code for the log.
fn database_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        ErrorKind::Command(command) => Some(command.code),
        _ => None,
    }
}
