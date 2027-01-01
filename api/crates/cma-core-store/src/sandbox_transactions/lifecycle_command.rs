//! Admit one Pause or Revive command and confirm its commit.
//!
//! The command checks the stored Sandbox, starts an operation or cancels the
//! one that is there, and leaves a receipt on the event of its change. Steps
//! of other owners are passed as functions and run in the same transaction.

use super::aggregate_commit::rules::body_failure;
use super::command_successor::{command_successor, CommandSuccession, LifecycleAdmission};
use super::lifecycle_command_rules::{
    cancellation_cause, command_asks_payer, command_attempts, command_commit, command_started,
    command_target, fresh_command, revive_readmits_agents, unstaged_pause, CommandAction,
    CommandAnswer, CommandCommit, CommandOrigin, CommandTarget, FreshCommand, UnstagedPause,
};
use super::lost_revive::{can_recover_lost_revive, LifecycleCommandReceipt, LostReviveRecords};
use super::phase_write::{driver_error, store_error, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::receiver_incarnation::read_epoch;
use super::retained_admission::{
    PauseAdmissionCalls, PauseCohortStage, RetainedPause, RetainedPauseCause, SameImageRevive,
};
use super::retained_admission_rules::number_after;
use super::revive_publication::admission::ReviveAdmissionCalls;
use super::sandbox_save::{stored_sequence, CheckCredit};
use super::{conflict, corrupt, ApplyError};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::credit_standing::owner_pause::pause_admission::credit_pause_owner_epoch;
use crate::credit_standing::{owner_pause::revive_may_write, CreditPreflight};
use crate::guarded::lifecycle_admission_filter;
use crate::retained_provider_readback::settled_loss_rollback;
use crate::sandbox_storage::event_records::event_id;
use crate::transaction_terminal::guarded::with_member_permit;
use crate::transaction_terminal::publication::commit_transaction;
use crate::transaction_terminal::{AdmittedTransaction, GuardedSession, GuardedTerminal as _};
use crate::work_publication;
use crate::work_schema::envelope::query;
use crate::workspace_revival::rules::revival_epoch;
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::{retry::contention_backoff, signed, transactions::is_confirmed_body_retry};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::store::{
    apply_sandbox_lifecycle_command, SandboxLifecycleCommand, SandboxLifecycleCommandApplication,
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandKind,
    SandboxLifecycleCommandOutcome, SandboxLifecycleCommandResult, SandboxLifecyclePauseCause,
    SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause};
use layer2_core::SandboxId;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::{ClientSession, Collection};
use serde::Serialize;

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// The event that an unknown commit may have stored.
pub type StoredEvent = mongodb::error::Result<Option<Document>>;

/// The result of a command, with the receipt of its event when it wrote one.
pub type StagedCommand = (
    SandboxLifecycleCommandResult,
    Option<LifecycleCommandReceipt>,
);

/// A session with the admission of the member that writes in it.
pub type AdmittedSession = (GuardedSession, Option<AdmittedTransaction>);

/// The steps of a command that belong to other owners. `L` is an audited Agent
/// log, `C` the evidence of a credit stop and `P` the proof of a Pause.
pub struct LifecycleCommandCalls<S, L, C, P> {
    /// Read the standing of the payer before the transaction.
    pub credit: for<'a> fn(&'a S, &'a Sandbox) -> BoxFuture<'a, Option<CreditPreflight>>,
    /// Open a session, admitted for this member when one is named.
    pub open: for<'a> fn(
        &'a S,
        Option<&'a str>,
    ) -> BoxFuture<'a, Result<AdmittedSession, SandboxStoreError>>,
    pub encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    /// The row of the active member, where members own the work.
    pub active_member: fn(&S, &WorkScope<'_>) -> Option<(Collection<Document>, Document)>,
    /// A revived Sandbox starts a new runtime for its payer.
    pub check_credit: CheckCredit<S>,
    /// Save the usage of the Sandbox that replaces this revision.
    pub record_saved: for<'a> fn(&'a S, &'a mut ClientSession, &'a Sandbox, u64) -> Step<'a, ()>,
    /// Write the next event of the Sandbox with its usage.
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, SandboxEvent>,
    /// Wait for the readback within its bound. The text names a missed bound.
    pub await_readback:
        fn(BoxFuture<'static, StoredEvent>) -> BoxFuture<'static, Result<StoredEvent, String>>,
    pub wake: fn(&S, &SandboxId),
    pub pause: PauseAdmissionCalls<S, L, C>,
    pub revive: ReviveAdmissionCalls<S, P>,
}

/// How one attempt of a command ended.
enum CommandAttempt {
    /// The answer needs no write.
    Known(SandboxLifecycleCommandResult),
    Written(SandboxLifecycleCommandResult),
    Unknown(
        SandboxLifecycleCommandResult,
        LifecycleCommandReceipt,
        mongodb::error::Error,
    ),
    Repeat,
}

#[doc(hidden)]
// formal: blocked — Name the kind of the command. | SandboxLifecycleCommandKind | Decided by sandbox_transactions::lifecycle_command_rules::command_asks_payer. | lifecycle_command::the_command_keeps_its_input_tags
pub fn action(command: &SandboxLifecycleCommand) -> CommandAction {
    match command.kind {
        SandboxLifecycleCommandKind::Pause { .. } => CommandAction::Pause,
        SandboxLifecycleCommandKind::Revive { .. } => CommandAction::Revive,
    }
}

#[doc(hidden)]
// formal: blocked — Name who admits the command. | LifecycleAdmission with Layer 2 SandboxControlRecord and WorkScope | Decided by sandbox_transactions::lifecycle_command_rules::command_attempts. | lifecycle_command::the_command_keeps_its_input_tags
pub fn origin(authority: LifecycleAdmission<'_, '_>) -> CommandOrigin {
    match authority {
        LifecycleAdmission::Command => CommandOrigin::Caller,
        LifecycleAdmission::DurableControl(_) => CommandOrigin::Control,
        LifecycleAdmission::LostRevive(_) => CommandOrigin::LostRevive,
    }
}

#[doc(hidden)]
// formal: blocked — Name what the command did. | SandboxLifecycleCommandResult | Decided by sandbox_transactions::lifecycle_command_rules::command_started. | lifecycle_command::the_command_keeps_its_input_tags
pub fn answer(result: &SandboxLifecycleCommandResult) -> CommandAnswer {
    match result {
        SandboxLifecycleCommandResult::Accepted(outcome) => match outcome.disposition {
            SandboxLifecycleCommandDisposition::Scheduled => CommandAnswer::Scheduled,
            SandboxLifecycleCommandDisposition::AlreadyScheduled => CommandAnswer::AlreadyScheduled,
            SandboxLifecycleCommandDisposition::AlreadySatisfied => CommandAnswer::AlreadySatisfied,
        },
        SandboxLifecycleCommandResult::NotEligible(_) => CommandAnswer::NotEligible,
    }
}

#[doc(hidden)]
// formal: blocked — Keep the reason of the command. | SandboxLifecyclePauseCause | Decided by sandbox_transactions::retained_admission_rules::pause_reason. | lifecycle_command::the_command_keeps_its_input_tags
pub fn pause_cause<'a, C>(cause: &SandboxLifecyclePauseCause) -> RetainedPauseCause<'a, C> {
    match cause {
        SandboxLifecyclePauseCause::Manual => RetainedPauseCause::Manual,
        SandboxLifecyclePauseCause::PrepaidFunding => RetainedPauseCause::PrepaidFunding,
    }
}

// formal: no decision — Return the Sandbox that the command leaves as it is.
fn not_eligible(expected: &Sandbox) -> StagedCommand {
    (
        SandboxLifecycleCommandResult::NotEligible(expected.clone()),
        None,
    )
}

/// Whether a Revive of this Sandbox may start a runtime that its payer pays.
// formal: core — Project the current runtime and in-flight state before the outside-transaction refresh. | cma_sandbox_domain::owner_pause::revive_may_write
pub fn revive_needs_credit(current: &Sandbox) -> bool {
    let phase = current.in_flight_operation().map(|lease| lease.phase);
    let resume_pause = current
        .retained_home_recovery()
        .and_then(|source| source.resume_pause.as_ref());
    revive_may_write(
        current.status,
        phase,
        current.runtime.is_some(),
        resume_pause.is_some(),
    )
}

/// The owner epoch that the row keeps for the next operation.
// formal: core — Read the stored epoch. | BSON | A damaged epoch is refused by its reader. | workspace_revival::rules::revival_epoch
pub fn retained_command_epoch(row: &Document) -> Result<u64, ApplyError> {
    read_epoch(row)
        .map(revival_epoch)
        .map_err(ApplyError::Domain)
}

/// The Sandbox of the caller is the one that the command names.
#[doc(hidden)]
// formal: blocked — Borrow the names and the revision of the Sandbox and of the command. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::lifecycle_command_rules::command_target. | lifecycle_command::a_foreign_command_reads_no_row
pub fn require_target(
    expected: &Sandbox,
    command: &SandboxLifecycleCommand,
) -> Result<(), ApplyError> {
    match command_target(
        (expected.id.as_str(), expected.owner.as_str()),
        (command.sandbox_id.as_str(), command.owner.as_str()),
        expected.revision,
        command.expected_revision,
    ) {
        CommandTarget::Held => Ok(()),
        CommandTarget::Missing => Err(ApplyError::Domain(SandboxStoreError::NotFound)),
        CommandTarget::Changed => Err(conflict()),
    }
}

/// The operation that the command starts on this Sandbox.
#[doc(hidden)]
// formal: blocked — Ask the Sandbox whether it is eligible for the command. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::lifecycle_command_rules::fresh_command. | lifecycle_command::only_an_eligible_sandbox_starts_an_operation
pub fn started_operation(expected: &Sandbox, command: &SandboxLifecycleCommand) -> FreshCommand {
    fresh_command(action(command), expected.status, |action| match action {
        CommandAction::Pause => expected.pause_eligibility().is_ok(),
        CommandAction::Revive => expected.revive_eligibility().is_ok(),
    })
}

/// The row that a cancellation may replace, and what it writes.
#[doc(hidden)]
// formal: blocked — Name the exact lease, revision and epoch of the operation, then encode its successor. | BSON and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::lifecycle_command_rules::cancellation_cause. A missing lease is a conflict. | lifecycle_command::a_cancellation_names_the_exact_operation
pub fn cancellation_write(
    row: &Document,
    expected: &Sandbox,
    next: &Sandbox,
    event: &SandboxEventKind,
    encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
) -> Result<(Document, Document), ApplyError> {
    let old_lease = expected.in_flight_operation().ok_or_else(conflict)?;
    let new_lease = next.in_flight_operation().ok_or_else(conflict)?;
    let old_custody = row.get("op_lease").cloned().ok_or_else(conflict)?;
    let predicate = lifecycle_admission_filter(
        expected.id.as_str(),
        Some(old_lease.op_fence),
        expected.status.as_str(),
        doc! {
            "owner": expected.owner.as_str(),
            "revision": signed(expected.revision, "predecessor revision").map_err(corrupt)?,
            "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
            "op_lease": old_custody,
            "channel_reuse_cleanup_execution": { "$exists": false },
        },
    )?;
    let predicate =
        work_publication::sandbox(predicate, expected.id.as_str()).map_err(ApplyError::Domain)?;
    let mut fields = encode(next).map_err(ApplyError::Domain)?;
    let cancels_pause = matches!(event, SandboxEventKind::PauseCancellationRequested { .. });
    if let Some(cause) = cancellation_cause(cancels_pause) {
        fields.insert(
            "op_lease.phase",
            bson::serialize_to_bson(&new_lease.phase).map_err(corrupt)?,
        );
        fields.insert(
            "op_rollback_cause",
            bson::serialize_to_bson(&cause).map_err(corrupt)?,
        );
    }
    Ok((query(predicate), doc! { "$set": fields }))
}

/// The receipt that the event of this command keeps.
///
/// It holds the exact result, so that a worker can advance the Sandbox while
/// an unknown commit is read back.
#[doc(hidden)]
// formal: blocked — Number the event after the stored one and take the digest of the whole result. | BSON and SHA-256 digest | Decided by sandbox_transactions::retained_admission_rules::number_after. | lifecycle_command::a_receipt_covers_the_whole_result
pub fn command_receipt(
    row: &Document,
    sandbox: &Sandbox,
    at: &str,
    kind: SandboxEventKind,
) -> Result<LifecycleCommandReceipt, ApplyError> {
    let seq = number_after(stored_sequence(row)?, 1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq,
        appended_at: at.to_owned(),
        kind,
    };
    let digest = content_digest(&(sandbox, sandbox.operation_lease(), &event)).map_err(corrupt)?;
    Ok(LifecycleCommandReceipt { event, digest })
}

impl CoreStore {
    /// Revive a Sandbox again after its last Revive lost the runtime.
    // formal: blocked — Send the command only for a parked rollback and tell whether it started an operation. | MongoDB driver | Decided by sandbox_transactions::lost_revive_rules::lost_revive_recoverable and sandbox_transactions::lifecycle_command_rules::command_started. | lifecycle_command::only_a_parked_rollback_is_revived_again
    pub async fn admit_after_lost_revive<S, L, C, P>(
        &self,
        store: &S,
        current: &Sandbox,
        scope: &WorkScope<'_>,
        calls: &LifecycleCommandCalls<S, L, C, P>,
    ) -> Result<bool, SandboxStoreError>
    where
        S: LostReviveRecords + CommandSuccession,
        P: Serialize,
    {
        if !can_recover_lost_revive(current) {
            return Ok(false);
        }
        let command = SandboxLifecycleCommand::revive(
            current.id.clone(),
            current.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::RuntimeLost,
        )
        .at_revision(current.revision);
        let authority = LifecycleAdmission::LostRevive(scope);
        self.commit_lifecycle_command(store, current, &command, authority, calls)
            .await
            .map(|result| command_started(answer(&result)))
    }

    /// Commit one command and wake the worker of its Sandbox.
    ///
    /// An unknown commit is never repeated. It counts only when the event with
    /// the receipt of this command is found.
    // formal: blocked — Ask for the standing of the payer, run the attempts within their bound and read an unknown commit back. | MongoDB driver | Decided by sandbox_transactions::lifecycle_command_rules::command_asks_payer and sandbox_transactions::lifecycle_command_rules::command_attempts. Spent attempts are a conflict. | lifecycle_command::an_unopened_session_ends_the_command
    pub async fn commit_lifecycle_command<S, L, C, P>(
        &self,
        store: &S,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
        authority: LifecycleAdmission<'_, '_>,
        calls: &LifecycleCommandCalls<S, L, C, P>,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError>
    where
        S: LostReviveRecords + CommandSuccession,
        P: Serialize,
    {
        let credit = if command_asks_payer(action(command)) {
            (calls.credit)(store, current).await
        } else {
            None
        };
        let member = match authority {
            LifecycleAdmission::LostRevive(scope) => Some(scope.member_instance_id),
            LifecycleAdmission::Command | LifecycleAdmission::DurableControl(_) => None,
        };
        for attempt in 0..command_attempts(origin(authority)) {
            contention_backoff(attempt).await;
            let (mut session, admission) = (calls.open)(store, member).await?;
            let write = (current, command);
            let attempted = self.attempt_lifecycle_command(
                store,
                &mut session,
                write,
                authority,
                credit.as_ref(),
                calls,
            );
            let result = match with_member_permit(admission, attempted).await? {
                CommandAttempt::Repeat => continue,
                CommandAttempt::Known(result) => return Ok(result),
                CommandAttempt::Written(result) => result,
                CommandAttempt::Unknown(result, receipt, error) => {
                    self.confirm_lifecycle_command(&session, receipt, error, calls.await_readback)
                        .await?;
                    result
                }
            };
            (calls.wake)(store, &current.id);
            return Ok(result);
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: blocked — Start the transaction, stage the command and commit it only with its receipt. | MongoDB driver | Decided by sandbox_transactions::aggregate_commit::rules::body_failure, sandbox_transactions::phase_write_rules::phase_next and sandbox_transactions::lifecycle_command_rules::command_commit. | lifecycle_command::an_unanswered_read_ends_the_command
    async fn attempt_lifecycle_command<S, L, C, P>(
        &self,
        store: &S,
        session: &mut ClientSession,
        (current, command): (&Sandbox, &SandboxLifecycleCommand),
        authority: LifecycleAdmission<'_, '_>,
        credit: Option<&CreditPreflight>,
        calls: &LifecycleCommandCalls<S, L, C, P>,
    ) -> Result<CommandAttempt, SandboxStoreError>
    where
        S: LostReviveRecords + CommandSuccession,
        P: Serialize,
    {
        let scope = TransactionScope::start(session)
            .await
            .map_err(unavailable)?;
        let write = (current, command);
        let staged = self
            .stage_lifecycle_command(store, scope, write, authority, credit, calls)
            .await;
        let (result, receipt) = match staged {
            Ok(staged) => staged,
            Err(error) => {
                let next = phase_next(body_failure(driver_error(&error), is_confirmed_body_retry));
                let _ = session.abort_guarded().await;
                return match next {
                    PhaseNext::Retry => Ok(CommandAttempt::Repeat),
                    _ => Err(store_error(error)),
                };
            }
        };
        let Some(receipt) = receipt else {
            session.abort_guarded().await.map_err(unavailable)?;
            return Ok(CommandAttempt::Known(result));
        };
        let committed = commit_transaction(session).await;
        match command_commit(committed, result, receipt) {
            CommandCommit::Written(result) => Ok(CommandAttempt::Written(result)),
            CommandCommit::Unknown(result, receipt, error) => {
                Ok(CommandAttempt::Unknown(result, receipt, error))
            }
            CommandCommit::Repeat => Ok(CommandAttempt::Repeat),
            CommandCommit::Failed(error) => Err(unavailable(error)),
        }
    }

    /// Accept an unknown commit only from the stored event of its receipt.
    // formal: blocked — Read the event within the bound of the caller. | MongoDB driver and async function | No choice here. The receipt judges the event. | lifecycle_command::a_missed_bound_leaves_the_commit_unknown
    pub async fn confirm_lifecycle_command(
        &self,
        session: &ClientSession,
        receipt: LifecycleCommandReceipt,
        error: mongodb::error::Error,
        await_readback: fn(
            BoxFuture<'static, StoredEvent>,
        ) -> BoxFuture<'static, Result<StoredEvent, String>>,
    ) -> Result<(), SandboxStoreError> {
        let reader = self.lifecycle_command_reader(&receipt, session, &error)?;
        let row = await_readback(Box::pin(reader))
            .await
            .map_err(SandboxStoreError::Unavailable)?
            .map_err(unavailable)?;
        receipt.confirm(row, error)
    }

    /// Write one command in the transaction of this scope. Without a receipt
    /// nothing was written.
    // formal: blocked — Check the target, the stored Sandbox and the lost Revive, number the operation, ask the payer, then write. | MongoDB driver, BSON and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::lifecycle_command_rules::command_target, sandbox_transactions::lifecycle_command_rules::fresh_command, sandbox_transactions::lifecycle_command_rules::command_asks_payer, sandbox_transactions::lifecycle_command_rules::unstaged_pause and worktrees::rules::cas_matched_one. A changed Sandbox is a conflict. | lifecycle_command::a_foreign_command_reads_no_row
    pub async fn stage_lifecycle_command<S, L, C, P>(
        &self,
        store: &S,
        mut scope: TransactionScope<'_>,
        (expected, command): (&Sandbox, &SandboxLifecycleCommand),
        authority: LifecycleAdmission<'_, '_>,
        credit: Option<&CreditPreflight>,
        calls: &LifecycleCommandCalls<S, L, C, P>,
    ) -> Result<StagedCommand, ApplyError>
    where
        S: LostReviveRecords + CommandSuccession,
        P: Serialize,
    {
        require_target(expected, command)?;
        let row = scope
            .find_one(
                &self.sandboxes(),
                doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() },
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let durable = store.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        if durable != *expected {
            return Err(conflict());
        }
        if let LifecycleAdmission::LostRevive(startup) = authority {
            if !settled_loss_rollback(expected, &row).map_err(ApplyError::Domain)? {
                return Ok(not_eligible(expected));
            }
            if let Some((members, member)) = (calls.active_member)(store, startup) {
                let locked = scope
                    .update_one(&members, member, doc! {"$inc": {"effect_revision": 1_i64}})
                    .await
                    .map_err(ApplyError::Driver)?;
                if !cas_matched_one(locked.matched_count) {
                    return Err(conflict());
                }
            }
        }
        let fresh = match started_operation(expected, command) {
            FreshCommand::NotEligible => return Ok(not_eligible(expected)),
            FreshCommand::Continue => None,
            FreshCommand::Start { request, kind } => {
                let lease = command_successor(store, &row, expected, kind, authority).await?;
                Some((request, lease))
            }
        };
        let lease = fresh.as_ref().map(|(_, lease)| lease.clone());
        let (candidate, event) =
            match apply_sandbox_lifecycle_command(expected.clone(), command, lease)
                .map_err(ApplyError::Domain)?
            {
                SandboxLifecycleCommandApplication::Accepted(outcome) => {
                    return Ok((SandboxLifecycleCommandResult::Accepted(outcome), None));
                }
                SandboxLifecycleCommandApplication::NotEligible(sandbox) => {
                    return Ok((SandboxLifecycleCommandResult::NotEligible(sandbox), None));
                }
                SandboxLifecycleCommandApplication::Commit { sandbox, event, .. } => {
                    (sandbox, event)
                }
            };
        if let Some((request, _)) = &fresh {
            (calls.pause.steps.validate)(&row, &durable, *request)?;
        }
        // An accepted replay returns above. Every fresh Revive mutation uses the
        // current payer on this session, including either cancellation form.
        if command_asks_payer(action(command)) {
            (calls.check_credit)(store, scope.session(), &durable, credit).await?;
        }
        let parent = (expected, &row);
        let (session, sandbox) = match (fresh, &command.kind) {
            (Some((_, lease)), SandboxLifecycleCommandKind::Pause { notice, cause }) => {
                let owner_epoch = credit_pause_owner_epoch(
                    retained_command_epoch(&row)?,
                    expected.operation_lease().is_some(),
                )
                .ok_or_else(conflict)?;
                let pause = RetainedPause {
                    operation_id: &lease.op_id,
                    owner_member: &lease.owner_member,
                    owner_epoch,
                    at: &command.requested_at,
                    cause: pause_cause(cause),
                    notice: notice.clone(),
                };
                let stage = self
                    .stage_pause_cohort(store, scope, parent, pause, &lease, &calls.pause)
                    .await?;
                match stage {
                    PauseCohortStage::Staged(session, pausing) => (session, pausing),
                    PauseCohortStage::Held(hold) => {
                        return match unstaged_pause(hold, origin(authority)) {
                            UnstagedPause::NotEligible => Ok(not_eligible(expected)),
                            UnstagedPause::Conflict => Err(conflict()),
                        };
                    }
                }
            }
            (Some((_, lease)), SandboxLifecycleCommandKind::Revive { cause }) => {
                let session = scope.release();
                let revive = SameImageRevive {
                    operation_id: &lease.op_id,
                    owner_member: &lease.owner_member,
                    owner_epoch: retained_command_epoch(&row)?,
                    cause: *cause,
                    at: &command.requested_at,
                    pending_followup_update: None,
                };
                let reviving = self
                    .stage_same_image_revive(store, session, parent, revive, &lease, &calls.revive)
                    .await?;
                if revive_readmits_agents(origin(authority)) {
                    self.readmit_lost_revive_agents(store, session, expected, &lease)
                        .await?;
                }
                (session, reviving)
            }
            (None, _) => {
                let session = scope.release();
                self.stage_lifecycle_cancellation(
                    store,
                    session,
                    parent,
                    (&candidate, &event),
                    calls,
                )
                .await?;
                (session, candidate)
            }
        };
        let receipt = self
            .mark_lifecycle_command(session, &row, &sandbox, &command.requested_at, event)
            .await?;
        let outcome = SandboxLifecycleCommandOutcome {
            sandbox,
            disposition: SandboxLifecycleCommandDisposition::Scheduled,
        };
        Ok((
            SandboxLifecycleCommandResult::Accepted(outcome),
            Some(receipt),
        ))
    }

    /// Leave the receipt of the command on the event that its change wrote.
    // formal: blocked — Mark exactly the next event of the Sandbox. | MongoDB driver | Decided by worktrees::rules::cas_matched_one. Another sequence is a conflict of the sequence. | lifecycle_command::an_unanswered_mark_leaves_no_receipt
    pub async fn mark_lifecycle_command(
        &self,
        session: &mut ClientSession,
        row: &Document,
        sandbox: &Sandbox,
        at: &str,
        kind: SandboxEventKind,
    ) -> Result<LifecycleCommandReceipt, ApplyError> {
        let receipt = command_receipt(row, sandbox, at, kind)?;
        let marked = self
            .sandbox_events()
            .update_one(
                doc! { "_id": event_id(&receipt.event.sandbox_id, receipt.event.seq) },
                doc! { "$set": { "lifecycle_command_receipt": &receipt.digest } },
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if !cas_matched_one(marked.matched_count) {
            return Err(ApplyError::Domain(SandboxStoreError::SequenceConflict));
        }
        Ok(receipt)
    }

    #[doc(hidden)]
    // formal: blocked — Replace the exact operation, then write its usage and its event. | MongoDB driver | Decided by worktrees::rules::cas_matched_one. | lifecycle_command::a_cancellation_without_an_operation_writes_nothing
    pub async fn stage_lifecycle_cancellation<S, L, C, P>(
        &self,
        store: &S,
        session: &mut ClientSession,
        (expected, row): (&Sandbox, &Document),
        (next, event): (&Sandbox, &SandboxEventKind),
        calls: &LifecycleCommandCalls<S, L, C, P>,
    ) -> Result<(), ApplyError> {
        let (predicate, change) = cancellation_write(row, expected, next, event, calls.encode)?;
        let advanced = self
            .sandboxes()
            .update_one(predicate, change)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if !cas_matched_one(advanced.matched_count) {
            return Err(conflict());
        }
        (calls.record_saved)(store, session, next, expected.revision).await?;
        let (at, event) = (next.updated_at.clone(), event.clone());
        (calls.append_event)(store, session, &next.id, at, event)
            .await
            .map(|_| ())
    }
}
