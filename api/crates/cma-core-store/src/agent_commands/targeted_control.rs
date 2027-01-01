use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use cma_core_store::agent_commands::turn_cancel::TurnCancelEffects;
use cma_core_store::command_control_resources::TargetRows;
use layer2_core::sandbox::agent_io::validate_command_reservation_policy;
use layer2_core::{
    ids::SandboxId,
    sandbox::{lifecycle::ActiveOpLease, AgentLogEntry, Sandbox},
};

use cma_core_store::agent_commands::targeted_control_fences::{
    self, revision_mode, rules::output_fence, ResourceWriteError,
};

use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedTargetedControl, CommandLedgerError, CommandReservation,
    QueuedInterruptBinding, TargetedControlInspection, TargetedControlReservation,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::Document;
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::ClientSession;

use super::{records, retry::CommandAdmissionRetries, ApplyError};
use crate::store::agent_conversation_store::ConversationReceipt;
use crate::store::agent_log_segments::{source_keys::CmaReadPort, StoreLogs};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_duplicate_key, is_transient,
    start_read_first_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
};

mod apply;
#[cfg(test)]
mod settlement_tests;
#[cfg(test)]
pub(in crate::store) use settlement_tests::TurnInterruptPublication;

pub(in crate::store) use cma_core_store::agent_commands::turn_cancel::matches_requested_stop;
pub(super) use cma_core_store::agent_commands::turn_cancel::{binding, validate_retained_cancel};

impl TurnCancelEffects for MongoSandboxStore {
    type Reads = CmaReadPort;

    fn agent_logs(&self) -> StoreLogs<'_> {
        self.logs()
    }

    async fn holds_sandbox_fence(
        &self,
        sandbox: &SandboxId,
        fence: u64,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        check_fence(&self.sandboxes, session, sandbox.as_str(), fence)
            .await
            .map(|fence| fence == FenceCheck::Current)
            .map_err(records::guard_error)
    }
}

impl MongoSandboxStore {
    /// Settle the exact turn captured before Op 6, after its interruption and
    /// the Paused Agent have been staged in the caller's transaction.
    pub async fn settle_pause_turn(
        &self,
        tx: &mut ClientSession,
        pause: &ActiveOpLease,
        previous: &Agent,
        agent_fence: u64,
        cutoff: &AgentLogEntry,
    ) -> Result<(), ApplyError> {
        self.core()
            .settle_paused_turn(self, pause, (previous, agent_fence), cutoff, tx)
            .await
    }
}

/// Called only for a fresh recorder or sealed stop in its ownership-fenced transaction.
pub(in crate::store) async fn settle_published_interrupt(
    store: &MongoSandboxStore,
    previous: &Agent,
    receipt: &ConversationReceipt,
    tx: &mut ClientSession,
) -> Result<(), ApplyError> {
    store
        .core()
        .settle_published_interrupt(store, previous, receipt, tx)
        .await
}

/// Check the actual capped deadline after the last fresh write. An already
/// committed receipt is recoverable regardless of how long ago it expired.
pub(super) fn require_live_cancel(record: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
    if record.queue_expired(&layer2_core::now_rfc3339()) {
        return Err(CommandLedgerError::Conflict);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Lookup,
    Reserve,
    Inspect,
}

/// Compose targeted admission with another command without committing either
/// half independently. All existing target, authority and resource fences apply.
pub(super) async fn reserve_in_session(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    replacement: Option<&CommandReservation>,
    queued: Option<&QueuedInterruptBinding>,
    session: &mut mongodb::ClientSession,
) -> Result<(AdmittedTargetedControl, Option<Box<AdmittedAgentCommand>>), ApplyError> {
    match apply::apply(store, request, Mode::Reserve, replacement, queued, session).await? {
        (TargetedControlInspection::Existing(value), message) => Ok((*value, message)),
        _ => Err(CommandLedgerError::Corrupt.into()),
    }
}

pub(super) async fn run(
    store: &MongoSandboxStore,
    request: TargetedControlReservation,
    create: bool,
) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
    let mode = if create { Mode::Reserve } else { Mode::Lookup };
    Ok(match execute(store, request, mode).await? {
        TargetedControlInspection::Existing(existing) => Some(*existing),
        TargetedControlInspection::Missing
        | TargetedControlInspection::MissingAfterOutputAdvance
        | TargetedControlInspection::NotAdmitted => None,
    })
}

pub(super) async fn inspect(
    store: &MongoSandboxStore,
    request: TargetedControlReservation,
) -> Result<TargetedControlInspection, CommandLedgerError> {
    execute(store, request, Mode::Inspect).await
}

async fn execute(
    store: &MongoSandboxStore,
    request: TargetedControlReservation,
    mode: Mode,
) -> Result<TargetedControlInspection, CommandLedgerError> {
    request.validate()?;
    let mut retries = CommandAdmissionRetries::with_deadline(
        request.command.authority_deadline,
        request.retry_deadline,
    );
    let mut attempt = 0_u32;
    while retries.next().await {
        attempt = attempt.saturating_add(1);
        request.command.require_current_authority()?;
        // Local Agent writers already use this scheduler. Waiting here keeps
        // the control transaction from repeatedly losing the same document
        // lock while preserving the existing authority/retry deadline.
        let _writer = if store.agent_control_write_coordination {
            match store
                .agent_writes
                .lock_until(&request.command.envelope.agent_id, retries.deadline())
                .await
            {
                Some(writer) => Some(writer),
                None => break,
            }
        } else {
            None
        };
        request.command.require_current_authority()?;
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        // A binding can write its authority fence before the resource read.
        // Otherwise the resource aggregate itself establishes the snapshot.
        if request.command.binding.is_some() {
            start_transaction(&mut session).await
        } else {
            start_read_first_transaction(&mut session).await
        }
        .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut session = GuardedSession::new(session, true);
        let result = match apply::apply(store, &request, mode, None, None, &mut session).await {
            Ok((result, _)) => result,
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                record_outcome("other_refused", attempt);
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                if is_confirmed_body_retry(&error) {
                    tracing::warn!(
                        agent_id = %request.command.envelope.agent_id,
                        response_id = %request.target.response_id,
                        ?mode, attempt,
                        transient = is_transient(&error),
                        duplicate_key = is_duplicate_key(&error),
                        database_code = database_code(&error),
                        "response control transaction retry"
                    );
                    continue;
                }
                record_outcome("other_refused", attempt);
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.command.require_current_authority() {
            let _ = session.abort_guarded().await;
            session.disarm();
            record_outcome("other_refused", attempt);
            return Err(error);
        }
        let mut session = session.disarm();
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                let outcome = match &result {
                    TargetedControlInspection::NotAdmitted => "not_admitted",
                    TargetedControlInspection::Existing(_)
                    | TargetedControlInspection::Missing
                    | TargetedControlInspection::MissingAfterOutputAdvance => "committed",
                };
                record_outcome(outcome, attempt);
                return Ok(result);
            }
            CommitOutcome::Retry(error) => {
                trace_rejection(&request, "commit", ApplyError::Driver(error));
                continue;
            }
            // Same-key recovery reads the command and sidecar atomically even
            // after the original response completes.
            CommitOutcome::Unknown(_) => {
                record_outcome("commit_unknown", attempt);
                return Err(CommandLedgerError::Unavailable);
            }
            CommitOutcome::Failed(_) => {
                record_outcome("commit_failed", attempt);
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

fn record_outcome(outcome: &'static str, attempts: u32) {
    metrics::counter!("cma_agent_control_admission_total", "outcome" => outcome).increment(1);
    metrics::histogram!("cma_agent_control_admission_attempts").record(attempts as f64);
}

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

fn database_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        ErrorKind::Command(command) => Some(command.code),
        _ => None,
    }
}

async fn current_control_resources(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    session: &mut ClientSession,
) -> Result<(Agent, Document, Sandbox, Option<u64>, bool, TargetRows), ApplyError> {
    store
        .bindings
        .conversation_authority(request.command.binding.as_ref(), session)
        .await
        .map_err(crate::store::bindings::command_fence_error)?;
    let (agent_row, agent, parent, policy_row, commands) = super::read_control_resources(
        store,
        &request.command.envelope.agent_id,
        Some(request),
        session,
    )
    .await?;
    let text_floor = request
        .permits_observed_output_advance()
        .then(|| {
            crate::store::cancel_output_revisions::floor(
                &agent_row,
                &agent,
                request.target.turn_sequence,
            )
        })
        .flatten();
    let presentation = request
        .permits_cancel_output_advance()
        .then(|| {
            crate::store::cancel_output_revisions::presentation_floor(
                &agent_row,
                &agent,
                request.target.turn_sequence,
            )
        })
        .flatten();
    let observed = output_fence(
        revision_mode(request.revision_policy),
        text_floor,
        presentation,
        request.observed_agent_revision,
        agent.revision,
    );
    request.validate_current_with_output_advance(&agent, &parent, observed.observed_advance)?;
    let policy = policy_row
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
    Ok((
        agent,
        agent_row,
        parent,
        observed.fresh_floor,
        observed.has_presentation,
        commands,
    ))
}

async fn fence_control_resources(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    agent: &layer2_core::sandbox::Agent,
    agent_row: &Document,
    parent: &layer2_core::sandbox::Sandbox,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let agent_filter =
        crate::store::agent_capacity_recovery::source::envelope_filter(agent, agent_row)
            .map_err(|_| ApplyError::Domain(CommandLedgerError::Corrupt));
    targeted_control_fences::resources(
        &store.agents,
        &store.sandboxes,
        agent_filter,
        &agent.created_at,
        parent,
        session,
        crate::store::work_schema::query,
    )
    .await
    .map_err(|error| match error {
        ResourceWriteError::Agent(error) => trace_rejection(request, "resources_agent", error),
        ResourceWriteError::Sandbox(error) => trace_rejection(request, "resources_parent", error),
        ResourceWriteError::SandboxRevision => CommandLedgerError::Corrupt.into(),
    })
}
