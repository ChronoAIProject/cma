//! Settle one confirmation through a bounded number of transactions.
use super::{parking::rules::parking_owned, InspectionConfirmation};
use crate::{
    sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts,
    sandbox_transactions::ApplyError,
    transaction_terminal::{
        guarded::{AdmittedTransaction, GuardedSession, GuardedTerminal as _},
        publication::{commit_transaction, start_transaction, CommitOutcome},
    },
    CoreStore,
};
use cma_kit_mongo::{retry::transient_retry_delay, transactions::is_transient};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{bounded, execution_owner, OwnershipError},
    sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, RuntimeBinding},
    AgentId,
};
use mongodb::{error::Error, ClientSession};
use std::{fmt::Display, future::Future};

pub mod rules;
use rules::{
    applied_step, commit_step, read_back, start_repeats, Applied, AppliedStep, CommitStep,
};

/// An open session, with the admission of its member while the transaction runs.
pub type AdmittedSession = (GuardedSession, Option<AdmittedTransaction>);

/// Open a session that may write for this Agent. The application owns the admission and its wait.
pub type OpenSession<S> =
    for<'a> fn(&'a S, &'a AgentId) -> BoxFuture<'a, Result<AdmittedSession, Error>>;

/// Fence the effect of this Agent in the transaction. The application owns the fence.
pub type FenceAgent<S> =
    for<'a> fn(&'a S, &'a AgentId, &'a mut ClientSession) -> BoxFuture<'a, Result<(), ApplyError>>;

/// One claimed park to confirm, with the two steps that the application still owns.
pub struct ClaimedPark<'a, S> {
    pub store: &'a S,
    pub core: &'a CoreStore,
    pub agent: &'a AgentId,
    pub confirmation: &'a InspectionConfirmation,
    pub open: OpenSession<S>,
    pub fence: FenceAgent<S>,
}

/// The claim that may have consumed a park.
pub struct ConsumingClaim<'a> {
    pub claimed: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub binding: &'a RuntimeBinding,
}

/// Confirm the park that this claim consumed. A process that parks nothing has nothing to confirm.
// formal: core — Confirm only while parking is enabled and Agents have owners. | MongoDB driver, clock and the running owner | A claim without a park is settled, and the whole confirmation has one time limit. | agent_inspection_park::parking::rules::parking_owned
pub async fn confirm_consumed_park<S: Sync>(
    core: &CoreStore,
    (enabled, owned): (bool, bool),
    (store, open, fence): (&S, OpenSession<S>, FenceAgent<S>),
    claim: &ConsumingClaim<'_>,
) -> Result<(), SandboxStoreError> {
    if !parking_owned(enabled, owned) {
        return Ok(());
    }
    let owner = execution_owner();
    let confirmation = core
        .inspection_confirmation(claim.claimed, owner.as_ref(), claim.lease, claim.binding)
        .await?;
    let Some(confirmation) = confirmation else {
        return Ok(());
    };
    let park = ClaimedPark {
        store,
        core,
        agent: &claim.claimed.id,
        confirmation: &confirmation,
        open,
        fence,
    };
    let confirmed = bounded(settle_confirmation(&park)).await;
    confirmed.map_err(super::unavailable)
}

/// Confirm once, and repeat only what is known to have left nothing behind.
// formal: core — Repeat a known abort within the attempts, and read an unknown commit back. | MongoDB driver, clock and the session and fence of the caller | The first attempt does not wait. A step and the result of another write cannot both occur, and the error is only forwarded. Also decided by agent_inspection_park::settlement::rules::start_repeats, agent_inspection_park::settlement::rules::commit_step, agent_inspection_park::settlement::rules::read_back, sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts. | agent_inspection_park::settlement::rules::applied_step
pub async fn settle_confirmation<S: Sync>(park: &ClaimedPark<'_, S>) -> Result<(), OwnershipError> {
    for attempt in retirement_receipt_attempts() {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let mut session = match start(park).await {
            Ok(session) => session,
            Err(error) => {
                if start_repeats(is_transient(&error)) {
                    continue;
                }
                return Err(unavailable(error));
            }
        };
        let applied = write(park, &mut session).await;
        let step = applied_step(Applied::from(&applied));
        if step == AppliedStep::Commit {
            match commit_step(commit(&mut session).await) {
                CommitStep::Confirmed => return Ok(()),
                CommitStep::Repeat => continue,
                CommitStep::ReadBack => {
                    drop(session);
                    let stored = park.core.inspection_confirmed(park.confirmation).await;
                    return read_back(stored.map_err(unavailable)?);
                }
                CommitStep::Fail(error) => return Err(unavailable(error)),
            }
        }
        abort(&mut session).await.map_err(unavailable)?;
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

// formal: blocked — Open a session of the application and begin its transaction. | MongoDB driver and the admission of the caller | A transaction that does not begin gives its admission back, and the error stays the original one. | inspection_settlement::an_admission_is_held_for_one_transaction
async fn start<S: Sync>(park: &ClaimedPark<'_, S>) -> Result<AdmittedSession, Error> {
    let (mut session, mut admission) = (park.open)(park.store, park.agent).await?;
    let begun = admitted(admission.as_ref(), start_transaction(&mut session)).await;
    if let Err(error) = begun {
        release(&mut admission);
        return Err(error);
    }
    Ok((session, admission))
}

/// Write the confirmation. `false` means that its claim is no longer stored.
// formal: no decision — Fence the Agent, then write both exact rows on the same session.
async fn write<S: Sync>(
    park: &ClaimedPark<'_, S>,
    (session, admission): &mut AdmittedSession,
) -> Result<bool, ApplyError> {
    let fenced = async {
        (park.fence)(park.store, park.agent, session).await?;
        let confirmation = park.confirmation;
        park.core
            .confirm_inspected_work(confirmation, session)
            .await
    };
    admitted(admission.as_ref(), fenced).await
}

// formal: no decision — Commit in the scope of the admission, then give the admission back.
async fn commit((session, admission): &mut AdmittedSession) -> CommitOutcome {
    let outcome = admitted(admission.as_ref(), commit_transaction(session)).await;
    release(admission);
    outcome
}

// formal: no decision — Abort in the scope of the admission, then give the admission back.
async fn abort((session, admission): &mut AdmittedSession) -> Result<(), Error> {
    let ended = admitted(admission.as_ref(), session.abort_guarded()).await;
    release(admission);
    ended
}

// formal: blocked — Run one step, in the scope of the admission when the member has one. | tokio task local | Both ways run the same step exactly once. | inspection_settlement::an_admission_is_held_for_one_transaction
async fn admitted<T>(admission: Option<&AdmittedTransaction>, step: impl Future<Output = T>) -> T {
    match admission {
        Some(admitted) => admitted.scope(step).await,
        None => step.await,
    }
}

// formal: blocked — Give the admission back once. | Admission guard | The server has settled the transaction, so no session is ended. | inspection_settlement::an_admission_is_held_for_one_transaction
fn release(admission: &mut Option<AdmittedTransaction>) {
    if let Some(admitted) = admission.take() {
        admitted.disarm();
    }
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
pub(super) fn unavailable(error: impl Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}
