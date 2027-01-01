//! Park an Agent whose runtime refused its inspection, through a bounded number of transactions.
use super::{
    agent_hash,
    settlement::{unavailable as unsettled, AdmittedSession},
    unavailable, NumberedPark,
};
use crate::{
    agent_worker_store::skill_claim::rules::{attempt_left, claim_step},
    agent_worker_transaction::startup_parents::ReadSandbox,
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    sandbox_transactions::ApplyError,
    transaction_terminal::{
        guarded::{with_member_permit, GuardedSession, GuardedTerminal as _},
        publication::{commit_transaction, start_transaction},
    },
    work_publication::{rules::FenceFailure, FenceError},
    CoreStore,
};
use cma_kit_mongo::transactions::is_transient;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{bounded, OwnershipError, OwnershipFailure, OwnershipToken},
    sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, RuntimeBinding},
};
use mongodb::{error::Error, ClientSession};

pub mod rules;
use rules::{park_committed, parking_owned, unknown_park, ParkedCommit};

/// Open a session that may write for this owner. The application owns the admission and its wait.
pub type OpenOwnerSession<S> =
    for<'a> fn(&'a S, &'a OwnershipToken) -> BoxFuture<'a, Result<AdmittedSession, OwnershipError>>;

/// Write the owner row of this token in the transaction. The application owns that row.
pub type FenceOwnerRow<S> = for<'a> fn(
    &'a S,
    &'a OwnershipToken,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), FenceError>>;

/// Whether the owner row still names this token.
pub type CheckOwner<S> =
    for<'a> fn(&'a S, &'a OwnershipToken) -> BoxFuture<'a, Result<(), OwnershipError>>;

/// What the application adds to a park.
pub struct ParkSteps<S> {
    pub open: OpenOwnerSession<S>,
    pub fence: FenceOwnerRow<S>,
    pub check: CheckOwner<S>,
    pub read_sandbox: ReadSandbox,
}

/// One refused inspection of the operation that this owner runs.
pub struct RefusedInspection<'a> {
    pub owner: &'a OwnershipToken,
    pub claimed: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub binding: &'a RuntimeBinding,
    pub failure: OwnershipFailure,
}

/// Park the Agent. `false` means that this process parks nothing, or that the operation is no longer its own.
// formal: core — Park only while parking is enabled and Agents have owners. | BSON, clock and tracing | The observed operation decides in NumberedPark::new, and the whole park has one time limit. | agent_inspection_park::parking::rules::parking_owned
pub async fn park_refused_inspection<S: Sync>(
    core: &CoreStore,
    enabled: bool,
    application: Option<(&S, &ParkSteps<S>)>,
    refused: &RefusedInspection<'_>,
) -> Result<bool, SandboxStoreError> {
    let (true, Some(application)) = (parking_owned(enabled, application.is_some()), application)
    else {
        return Ok(false);
    };
    let (owner, claimed, lease) = (refused.owner, refused.claimed, refused.lease);
    let Some(park) = NumberedPark::new(owner, claimed, lease, refused.failure)? else {
        return Ok(false);
    };
    let parked = bounded(settle_park(core, application, refused, &park)).await;
    let Some(id) = parked.map_err(unavailable)? else {
        return Ok(false);
    };
    log_numbered_park(refused, &id, park.epoch);
    Ok(true)
}

/// Park once, and repeat only what is known to have left nothing behind.
// formal: blocked — Repeat an attempt without an answer within the attempts, and read an unknown commit back. | MongoDB driver and the session of the caller | Decided by agent_inspection_park::parking::rules::park_committed. The last attempt without an answer is unavailable. | inspection_parking::only_a_passing_error_parks_again
async fn settle_park<S: Sync>(
    core: &CoreStore,
    application: (&S, &ParkSteps<S>),
    refused: &RefusedInspection<'_>,
    park: &NumberedPark,
) -> Result<Option<String>, OwnershipError> {
    let (store, steps) = application;
    for _ in 0..TRANSACTION_ATTEMPTS {
        let (mut session, admission) = (steps.open)(store, refused.owner).await?;
        let attempt = attempt(core, application, refused, park, &mut session);
        let Some(settled) = with_member_permit(admission, attempt).await? else {
            continue;
        };
        return match settled {
            None => Ok(None),
            Some(ParkedCommit::Stored(id)) => Ok(Some(id)),
            Some(ParkedCommit::Unknown { id, error }) => {
                read_back(core, application, refused, park, (id, error)).await
            }
        };
    }
    Err(OwnershipError::Unavailable(
        "inspection park transaction did not settle".into(),
    ))
}

/// Run one attempt. Without an answer it left nothing behind, and another one may follow.
// formal: core — Commit only a written park, and end the transaction before every other answer. | MongoDB driver | A transaction that does not begin and a failed abort are the answer. Also decided by agent_worker_store::skill_claim::rules::attempt_left, agent_inspection_park::parking::rules::park_committed. | agent_worker_store::skill_claim::rules::claim_step
async fn attempt<S: Sync>(
    core: &CoreStore,
    application: (&S, &ParkSteps<S>),
    refused: &RefusedInspection<'_>,
    park: &NumberedPark,
    session: &mut GuardedSession,
) -> Result<Option<Option<ParkedCommit<String, Error>>>, OwnershipError> {
    start_transaction(session).await.map_err(unsettled)?;
    let written = write(core, application, refused, park, session).await;
    let conflict = |refusal: &SandboxStoreError| matches!(refusal, SandboxStoreError::Conflict);
    let id = match claim_step(written, conflict, is_transient) {
        Ok(id) => id,
        Err(leave) => {
            session.abort_guarded().await.map_err(unsettled)?;
            return attempt_left(leave, unavailable).map_err(unsettled);
        }
    };
    park_committed(id, commit_transaction(session).await, unsettled)
}

/// Write the park. None means that the observed operation or its parent is no longer stored.
// formal: no decision — Fence the owner, then write both exact rows on the same session.
async fn write<S: Sync>(
    core: &CoreStore,
    (store, steps): (&S, &ParkSteps<S>),
    refused: &RefusedInspection<'_>,
    park: &NumberedPark,
    session: &mut ClientSession,
) -> Result<Option<String>, FenceError> {
    (steps.fence)(store, refused.owner, session).await?;
    let (claimed, binding) = (refused.claimed, refused.binding);
    let parked = core
        .park_inspected_work(claimed, binding, park, steps.read_sandbox, session)
        .await?;
    Ok(parked)
}

/// Settle a commit whose result is unknown by the stored park and the present owner.
// formal: core — Answer with a stored park only while the owner is current, and report an unstored one. | MongoDB driver and the owner row of the application | The park is read before its owner. | agent_inspection_park::parking::rules::unknown_park
async fn read_back<S: Sync>(
    core: &CoreStore,
    (store, steps): (&S, &ParkSteps<S>),
    refused: &RefusedInspection<'_>,
    park: &NumberedPark,
    (id, error): (String, Error),
) -> Result<Option<String>, OwnershipError> {
    let recorded = core.inspection_park_recorded(park, &id).await;
    let recorded = recorded.map_err(unsettled)?;
    let owned = (steps.check)(store, refused.owner).await;
    unknown_park(owned, recorded, id, || {
        OwnershipError::Unavailable(format!("inspection park commit remained unknown: {error}"))
    })
}

// The impl names the type itself, because the proof inventory cannot assign an impl on an alias.
impl From<ApplyError> for FenceFailure<SandboxStoreError, Error> {
    // formal: blocked — Keep the category and the payload of the write error. | Sandbox write error with a MongoDB driver payload | Each of the two categories keeps its name and its payload. | inspection_parking::each_write_error_keeps_its_category
    fn from(error: ApplyError) -> Self {
        match error {
            ApplyError::Domain(error) => Self::Domain(error),
            ApplyError::Driver(error) => Self::Driver(error),
        }
    }
}

// formal: blocked — Log the recorded park for operators. | tracing subscriber | The line carries the digest, epoch, identity, operation and reported failure. | inspection_parking::a_refused_inspection_parks_its_own_operation
fn log_numbered_park(refused: &RefusedInspection<'_>, id: &str, epoch: i64) {
    let failure = refused.failure;
    tracing::warn!(
        agent_hash = %agent_hash(&refused.claimed.id), epoch, park_id = %id,
        operation = ?refused.lease.op_kind, phase = failure.phase.as_str(),
        reason = failure.reason.as_str(), http_status = failure.http_status,
        "Agent runtime inspection parked"
    );
}
