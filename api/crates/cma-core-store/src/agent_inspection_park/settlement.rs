//! Settle one confirmation through a bounded number of transactions.
use crate::{
    sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts,
    sandbox_transactions::ApplyError, transaction_terminal::publication::CommitOutcome,
};
use cma_kit_mongo::{retry::transient_retry_delay, transactions::is_transient};
use layer2_core::{agent_ownership::OwnershipError, sandbox::store::SandboxStoreError};
use mongodb::error::Error;
use std::{fmt::Display, future::Future};

pub mod rules;
use rules::{
    applied_step, commit_step, read_back, start_repeats, Applied, AppliedStep, CommitStep,
};

/// The transactions of one admitted member. The application opens and fences them.
pub trait ConfirmTransaction {
    type Session: Send;
    fn start(&mut self) -> impl Future<Output = Result<Self::Session, Error>> + Send;
    /// Write the confirmation. `false` means that its claim is no longer stored.
    fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send;
    fn abort(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<(), Error>> + Send;
    fn commit(&mut self, session: &mut Self::Session)
        -> impl Future<Output = CommitOutcome> + Send;
    /// Read whether the confirmation is stored.
    fn confirmed(&mut self) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send;
}

/// Confirm once, and repeat only what is known to have left nothing behind.
// formal: core — Repeat a known abort within the attempts, and read an unknown commit back. | MongoDB driver, clock and the transactions of the caller | The first attempt does not wait. Also decided by agent_inspection_park::settlement::rules::start_repeats, agent_inspection_park::settlement::rules::commit_step, agent_inspection_park::settlement::rules::read_back, sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts. | agent_inspection_park::settlement::rules::applied_step
pub async fn settle_confirmation<T: ConfirmTransaction + Send>(
    transaction: &mut T,
) -> Result<(), OwnershipError> {
    for attempt in retirement_receipt_attempts() {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let mut session = match transaction.start().await {
            Ok(session) => session,
            Err(error) => {
                if start_repeats(is_transient(&error)) {
                    continue;
                }
                return Err(unavailable(error));
            }
        };
        let applied = transaction.apply(&mut session).await;
        let step = applied_step(Applied::from(&applied));
        if step == AppliedStep::Commit {
            match commit_step(transaction.commit(&mut session).await) {
                CommitStep::Confirmed => return Ok(()),
                CommitStep::Repeat => continue,
                CommitStep::ReadBack => {
                    drop(session);
                    return read_back(transaction.confirmed().await.map_err(unavailable)?);
                }
                CommitStep::Fail(error) => return Err(unavailable(error)),
            }
        }
        transaction.abort(&mut session).await.map_err(unavailable)?;
        match (step, applied) {
            (AppliedStep::Repeat, _) => continue,
            (AppliedStep::Fail, Err(error)) => return Err(refused(error)),
            _ => return Err(OwnershipError::Stale),
        }
    }
    Err(OwnershipError::Unavailable(
        "inspection park confirmation transaction did not settle".into(),
    ))
}

impl From<&Result<bool, ApplyError>> for Applied {
    // formal: blocked — Name the result of the write; a driver error is transient only by the label check of the Kit. | MongoDB driver error | Decided by cma_kit_mongo::transactions::rules::failure_label. The verifier does not see the driver error; the test names every result. | inspection_settlement::every_write_result_has_its_name
    fn from(result: &Result<bool, ApplyError>) -> Self {
        match result {
            Ok(true) => Self::Written,
            Ok(false) => Self::Unchanged,
            Err(ApplyError::Driver(error)) if is_transient(error) => Self::Transient,
            Err(ApplyError::Driver(_) | ApplyError::Domain(_)) => Self::Refused,
        }
    }
}

// formal: blocked — Report the refusal, a driver error as an unavailable store. | Rust Display and String | Both errors keep their text. | inspection_settlement::a_refused_write_keeps_its_text
fn refused(error: ApplyError) -> OwnershipError {
    match error {
        ApplyError::Domain(error) => unavailable(error),
        ApplyError::Driver(error) => unavailable(SandboxStoreError::Unavailable(error.to_string())),
    }
}

// formal: blocked — Report an error as unavailable ownership with its text. | Rust Display and String | The text is copied unchanged. | inspection_settlement::a_refused_write_keeps_its_text
fn unavailable(error: impl Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}
