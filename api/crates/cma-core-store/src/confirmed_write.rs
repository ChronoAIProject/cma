//! A write transaction that is repeated after a lost race. When its commit has no reply, the stored result decides.

use std::future::Future;

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Timestamp, error::Error, Client, ClientSession};

use crate::reconciliation_wait::wait_for_reconciliation;
use crate::sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts;
use crate::sandbox_transactions::{
    retirement_attempts::{
        rules::{retirement_commit_step, RetirementCommit},
        AttemptFuture, RetirementAttemptError,
    },
    ApplyError,
};
use crate::transaction_terminal::{publication::CommitOutcome, GuardedTerminal as _};

pub mod rules;
use rules::{unsent_write_step, UnsentEnd, UnsentWrite};

/// What one attempt left in its open transaction.
pub enum Attempted<T, W> {
    /// The answer was stored before, so nothing is committed.
    Kept(T),
    /// The commit stores this answer. The record finds it when the commit has no reply.
    Written { answer: T, record: W },
}

/// A commit without a reply, at the last operation time of its session.
pub struct LostCommit {
    pub time: Timestamp,
    pub error: String,
}

/// The texts of one kind of write.
#[derive(Clone, Copy)]
pub struct WriteReports {
    /// The name of the bounded wait for the stored result.
    pub wait: &'static str,
    /// A commit has no reply, and its session has no operation time.
    pub untimed: fn(&Error) -> String,
    /// The bounded wait ended without a result: its reason and the commit error.
    pub late: fn(&str, &str) -> String,
    /// Every attempt was lost: the last driver error.
    pub exhausted: fn(&str) -> String,
}

enum Round<T> {
    Finished(T),
    Again(String),
}

// formal: blocked — Report a driver error as an unavailable store. | MongoDB driver error | One target for each error. | confirmed_write::a_failed_commit_keeps_its_error
fn unavailable(error: Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// The attempt starts the transaction itself and borrows what it reads from the context. `confirm` reads the stored result in its own task, so it owns what it reads with.
// formal: core — Make at most five attempts and report the last driver error after them. | tokio | Every attempt has its own session. | sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts
pub async fn confirmed_write<C, T, W, F>(
    client: &Client,
    reports: WriteReports,
    context: &C,
    attempt: impl for<'a> Fn(&'a mut ClientSession, &'a C) -> AttemptFuture<'a, Attempted<T, W>>,
    commit: impl AsyncFn(&mut ClientSession) -> CommitOutcome,
    confirm: impl Fn(T, W, LostCommit) -> F,
) -> Result<T, SandboxStoreError>
where
    F: Future<Output = Result<T, SandboxStoreError>> + Send + 'static,
    T: Send + 'static,
{
    let mut last = String::new();
    for _ in retirement_receipt_attempts() {
        match write_round(client, reports, context, &attempt, &commit, &confirm).await? {
            Round::Finished(answer) => return Ok(answer),
            Round::Again(error) => last = error,
        }
        tokio::task::yield_now().await;
    }
    Err(SandboxStoreError::Unavailable((reports.exhausted)(&last)))
}

// formal: blocked — Run one attempt and hand its end to the rule of that end. | MongoDB driver and the caller's attempt | One place for each end. An answer that was stored before is given after an abort. | confirmed_write::a_kept_answer_is_never_committed
async fn write_round<C, T, W, F>(
    client: &Client,
    reports: WriteReports,
    context: &C,
    attempt: &impl for<'a> Fn(&'a mut ClientSession, &'a C) -> AttemptFuture<'a, Attempted<T, W>>,
    commit: &impl AsyncFn(&mut ClientSession) -> CommitOutcome,
    confirm: &impl Fn(T, W, LostCommit) -> F,
) -> Result<Round<T>, SandboxStoreError>
where
    F: Future<Output = Result<T, SandboxStoreError>> + Send + 'static,
    T: Send + 'static,
{
    let mut session = client.start_session().await.map_err(unavailable)?;
    match attempt(&mut session, context).await {
        Ok(Attempted::Kept(answer)) => {
            let _ = session.abort_guarded().await;
            Ok(Round::Finished(answer))
        }
        Ok(Attempted::Written { answer, record }) => {
            let outcome = commit(&mut session).await;
            let time = session.operation_time();
            settle_commit(outcome, time, (answer, record), reports, confirm).await
        }
        Err(error) => settle_unsent(&mut session, error).await,
    }
}

// formal: core — Abort a transaction without a commit and judge why it has none. | MongoDB driver | An error of the abort call is ignored, as before. | confirmed_write::rules::unsent_write_step
async fn settle_unsent<T>(
    session: &mut ClientSession,
    error: RetirementAttemptError,
) -> Result<Round<T>, SandboxStoreError> {
    let step = unsent_write_step(unsent_write(error));
    if step.abort {
        let _ = session.abort_guarded().await;
    }
    match step.end {
        UnsentEnd::Again(error) => Ok(Round::Again(error.to_string())),
        UnsentEnd::Unavailable(error) => Err(unavailable(error)),
        UnsentEnd::Refused(refusal) => Err(refusal),
    }
}

// formal: blocked — Keep the place, the error and the driver's own label of a failure. | MongoDB driver error | One word for each place. | confirmed_write::a_lost_attempt_is_aborted_and_repeated
fn unsent_write(error: RetirementAttemptError) -> UnsentWrite<SandboxStoreError, Error> {
    match error {
        RetirementAttemptError::Start(error) => UnsentWrite::NotStarted {
            transient: is_transient(&error),
            error,
        },
        RetirementAttemptError::Body(ApplyError::Driver(error)) => UnsentWrite::Driver {
            transient: is_transient(&error),
            error,
        },
        RetirementAttemptError::Body(ApplyError::Domain(refusal)) => UnsentWrite::Refused(refusal),
    }
}

// formal: core — Give the answer of a confirmed commit, and read the stored result of a commit without a reply. | MongoDB driver | A commit without a reply is never sent again as a new write. | sandbox_transactions::retirement_attempts::rules::retirement_commit_step
async fn settle_commit<T, W, F>(
    outcome: CommitOutcome,
    time: Option<Timestamp>,
    written: (T, W),
    reports: WriteReports,
    confirm: &impl Fn(T, W, LostCommit) -> F,
) -> Result<Round<T>, SandboxStoreError>
where
    F: Future<Output = Result<T, SandboxStoreError>> + Send + 'static,
    T: Send + 'static,
{
    let report = commit_report(&outcome);
    match retirement_commit_step(outcome, written) {
        RetirementCommit::Sealed((answer, _)) => Ok(Round::Finished(answer)),
        RetirementCommit::Again => Ok(Round::Again(report)),
        RetirementCommit::Confirm((answer, record), error) => {
            let lost = lost_commit(time, &error, reports)?;
            let stored = confirm(answer, record, lost);
            read_stored(reports, &report, stored)
                .await
                .map(Round::Finished)
        }
        RetirementCommit::Unavailable(error) => Err(unavailable(error)),
    }
}

// formal: blocked — Read the text of the error in a commit result. | MongoDB driver error | A confirmed commit has none. | confirmed_write::a_lost_attempt_is_aborted_and_repeated
fn commit_report(outcome: &CommitOutcome) -> String {
    match outcome {
        CommitOutcome::Committed => String::new(),
        CommitOutcome::Retry(error)
        | CommitOutcome::Unknown(error)
        | CommitOutcome::Failed(error) => error.to_string(),
    }
}

// formal: blocked — Name the time at which the stored result is read. | MongoDB driver session | Without an operation time nothing is read and the commit stays unavailable. | confirmed_write::a_commit_without_a_reply_and_without_a_time_reads_nothing
fn lost_commit(
    time: Option<Timestamp>,
    error: &Error,
    reports: WriteReports,
) -> Result<LostCommit, SandboxStoreError> {
    let time = time.ok_or_else(|| SandboxStoreError::Unavailable((reports.untimed)(error)))?;
    let error = error.to_string();
    Ok(LostCommit { time, error })
}

// formal: blocked — Wait for the stored result and name a wait that ended without one. | Tokio task | The wait has its own rule. No choice here. | confirmed_write::a_read_that_ends_without_a_result_names_the_commit
async fn read_stored<T: Send + 'static>(
    reports: WriteReports,
    commit_error: &str,
    stored: impl Future<Output = Result<T, SandboxStoreError>> + Send + 'static,
) -> Result<T, SandboxStoreError> {
    wait_for_reconciliation(reports.wait, stored)
        .await
        .map_err(|reason| SandboxStoreError::Unavailable((reports.late)(&reason, commit_error)))?
}
