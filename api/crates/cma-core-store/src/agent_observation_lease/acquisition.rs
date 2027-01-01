//! Acquire the stored read custody of one Agent. The lease and the fence of its source commit together.
use super::{
    custody::{facts, filter, ObservationDestinationError, LEASE_MS},
    read, unavailable,
};
use crate::{
    agent_log_segments::writer_commit::rules::stored_exactly,
    sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts,
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        with_member_permit, AdmittedTransaction, GuardedSession, GuardedTerminal,
    },
    CoreStore,
};
use cma_kit_mongo::transactions::is_confirmed_body_retry;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{Member, Membership, OwnershipError, PROTOCOL_VERSION},
    ids::AgentId,
    sandbox::{
        agent_observation::AgentObservationToken, store::SandboxStoreError, Agent, AgentReadError,
    },
};
use mongodb::{
    bson::{doc, DateTime, Document},
    error::Error,
    options::ReturnDocument,
    results::UpdateResult,
    ClientSession,
};
use std::time::Duration;
use tokio::time::Instant;

pub mod rules;
use rules::*;

/// The read custody that one request asks for.
#[derive(Clone, Copy)]
pub struct ObservationClaim<'a> {
    pub id: &'a AgentId,
    pub created_at: &'a str,
    /// The member that shall serve the reads.
    pub instance: &'a str,
    /// The live custody that this request found without a serving member.
    pub replace: Option<&'a AgentObservationToken>,
}

/// Read the registered members of the application.
pub type ReadMembership<S> = for<'a> fn(&'a S) -> BoxFuture<'a, Result<Membership, AgentReadError>>;

/// Open a session that these members admitted for writing before the end of the wait.
pub type OpenForMembers<S> = for<'a> fn(
    &'a S,
    &'a [&'a str],
    Instant,
) -> BoxFuture<
    'a,
    Result<(GuardedSession, Option<AdmittedTransaction>), AgentReadError>,
>;

/// The write of one member row.
pub type MemberWrite<'a> = BoxFuture<'a, Result<UpdateResult, Error>>;

/// Account the write of one member row in this session under this name.
pub type ObserveMemberWrite<S> =
    for<'a> fn(&S, &'static str, &str, &Document, MemberWrite<'a>) -> MemberWrite<'a>;

/// The rows of the store, and what the application still owns of an acquisition.
pub struct AcquisitionSource<'a, S> {
    pub store: &'a S,
    pub core: &'a CoreStore,
    /// The collection of the registered members.
    pub members: &'a str,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_member: fn(&Document) -> Result<Member, OwnershipError>,
    pub membership: ReadMembership<S>,
    pub open: OpenForMembers<S>,
    pub observe_member_write: ObserveMemberWrite<S>,
}

/// Why the transaction of an acquisition wrote no lease.
#[derive(Debug, thiserror::Error)]
pub enum AcquisitionError {
    #[error(transparent)]
    Read(#[from] AgentReadError),
    #[error("observation member unavailable")]
    MemberUnavailable,
    #[error(transparent)]
    Driver(#[from] Error),
}

// formal: blocked — Name the failure; a driver error is a confirmed abort only by the check of the Kit. | MongoDB driver error | Decided by cma_kit_mongo::transactions::rules::body_retry. The verifier does not see the driver error; the test names every failure. | observation_acquisition::every_failure_of_an_attempt_has_its_name
pub fn failure_name(error: &AcquisitionError) -> AcquisitionFailure {
    match error {
        AcquisitionError::Read(_) => AcquisitionFailure::Read,
        AcquisitionError::MemberUnavailable => AcquisitionFailure::MemberUnavailable,
        AcquisitionError::Driver(error) if is_confirmed_body_retry(error) => {
            AcquisitionFailure::Aborted
        }
        AcquisitionError::Driver(_) => AcquisitionFailure::Driver,
    }
}

// formal: blocked — Report the failure of an attempt that is not repeated. | MongoDB driver error and Layer 2 read error | A refusal keeps its text, a driver error is unavailable, and a missing member keeps its own answer. | observation_acquisition::every_failure_of_an_attempt_has_its_name
pub fn refused(error: AcquisitionError) -> ObservationDestinationError {
    match error {
        AcquisitionError::Read(error) => ObservationDestinationError::Dependency(error),
        AcquisitionError::MemberUnavailable => ObservationDestinationError::MemberUnavailable,
        AcquisitionError::Driver(error) => {
            ObservationDestinationError::Dependency(unavailable(error))
        }
    }
}

// formal: no decision — Report an acquisition that found no free moment in its time.
fn contention() -> ObservationDestinationError {
    ObservationDestinationError::Dependency(unavailable("observation acquisition contention"))
}

/// Acquire the custody, or take the one of a concurrent winner that can serve this read.
// formal: core — Repeat only what the server aborted, and look for a usable winner before each repetition. | MongoDB driver, clock and the write admission of the application | The first attempt does not wait. Also decided by agent_observation_lease::acquisition::rules::acquisition_late, agent_observation_lease::acquisition::rules::members_to_admit, sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts. | agent_observation_lease::acquisition::rules::acquisition_delay
pub async fn acquire<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    claim: ObservationClaim<'_>,
    until: Instant,
) -> Result<Document, ObservationDestinationError> {
    for attempt in retirement_receipt_attempts() {
        if let Some(delay) = acquisition_delay(attempt) {
            let wait = tokio::time::sleep(Duration::from_millis(delay));
            let timed_out = tokio::time::timeout_at(until, wait).await.is_err();
            if acquisition_late(timed_out, Instant::now() >= until) {
                return Err(contention());
            }
            if let Some(row) = usable_winner(source, claim).await? {
                return Ok(row);
            }
        }
        let holder = claim.replace.map(|token| token.instance_id.as_str());
        let members = match members_to_admit(holder, claim.instance) {
            Some((holder, instance)) => vec![holder, instance],
            None => vec![],
        };
        let (mut session, admission) = (source.open)(source.store, &members, until).await?;
        let acquired =
            with_member_permit(admission, attempt_once(source, claim, &mut session)).await?;
        if let Some(row) = acquired {
            return Ok(row);
        }
    }
    Err(contention())
}

/// A concurrent winner saves another source write only if its custody is usable.
/// An unexpired row alone proves no placement.
// formal: core — Take the stored lease only when it is live, belongs to this Agent and has a serving member. | MongoDB driver and Layer 2 membership | Read the lease first and the membership after it. | agent_observation_lease::acquisition::rules::winner_usable
async fn usable_winner<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    claim: ObservationClaim<'_>,
) -> Result<Option<Document>, ObservationDestinationError> {
    let live = doc! {
        "_id": claim.id.as_str(), "$expr": {"$gt": ["$expires_at", "$$NOW"]},
    };
    let stored = source.core.observation_rows().find_one(live).await;
    let Some(row) = stored.map_err(unavailable)? else {
        return Ok(None);
    };
    let winner = read(&row)?;
    let membership = (source.membership)(source.store).await?;
    let usable = winner_usable(&facts(&winner), claim.created_at, &membership)
        .map_err(|_| unavailable("read custody incarnation changed"))?;
    Ok(usable.then_some(row))
}

/// Run one transaction. No row means that the server ended it and nothing was stored.
// formal: core — Commit only a written lease, and repeat only an attempt that the server aborted. | MongoDB driver and guarded session | Name the failure before the abort. A server-confirmed abort can make the abort itself fail, so its answer is only reported. Also decided by agent_observation_lease::acquisition::rules::acquired. | agent_observation_lease::acquisition::rules::acquisition_repeats
async fn attempt_once<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    claim: ObservationClaim<'_>,
    session: &mut GuardedSession,
) -> Result<Option<Document>, ObservationDestinationError> {
    start_transaction(session).await.map_err(unavailable)?;
    let row = match acquire_in_session(source, claim, session).await {
        Ok(row) => row,
        Err(error) => {
            let repeats = acquisition_repeats(failure_name(&error));
            if session.abort_guarded().await.is_err() {
                tracing::warn!(target: "cma::store::agent_observation::acquisition",
                    "observation acquisition abort was not acknowledged");
            }
            return if repeats {
                Ok(None)
            } else {
                Err(refused(error))
            };
        }
    };
    let outcome = commit_transaction(session).await;
    Ok(acquired(outcome, row).map_err(unavailable)?)
}

/// Write the lease and the fence of its source in the caller's transaction.
// formal: core — Keep a live lease, or give an ended one and one without a serving member to the new member. | MongoDB driver and typed equality | Open the snapshot with a read, so that a cancelled first command leaves no source or member lock. The write of the Agent conflicts with its deletion, so no observer is stored after its cleanup. Also decided by agent_observation_lease::acquisition::rules::custody_start, agent_observation_lease::acquisition::rules::claim_fits, agent_observation_lease::acquisition::rules::holder_step, agent_observation_lease::acquisition::rules::member_in_state, agent_log_segments::writer_commit::rules::stored_exactly, agent_observation_lease::acquisition::rules::acquisition_postimage and agent_observation_lease::acquisition::rules::acquisition_epoch and agent_observation_lease::acquisition::rules::acquisition_clock. | agent_observation_lease::acquisition::rules::custody_use
pub async fn acquire_in_session<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    claim: ObservationClaim<'_>,
    session: &mut ClientSession,
) -> Result<Document, AcquisitionError> {
    let id = claim.id.as_str();
    let mut rows = source
        .core
        .observation_rows()
        .aggregate([
            doc! {"$match": {"_id": id}},
            doc! {"$set": {"lease_is_live": {"$gt": ["$expires_at", "$$NOW"]}}},
        ])
        .session(&mut *session)
        .await?;
    let stored = rows.next(&mut *session).await.transpose()?;
    let agent = source
        .core
        .agents()
        .find_one_and_update(
            doc! {"_id": id, "record.created_at": claim.created_at},
            doc! {"$inc": {"resource_share_guard": 1_i64}},
        )
        .session(&mut *session)
        .await?
        .ok_or_else(|| unavailable("observation source absent or replaced"))?;
    (source.read_agent)(&agent).map_err(unavailable)?;
    let current = match (
        custody_start(stored.is_some(), claim.replace.is_some()),
        stored,
    ) {
        (CustodyStart::Use, Some(row)) => row,
        (CustodyStart::Create, _) => create(source, claim, session).await?,
        _ => return Err(unavailable("read custody disappeared").into()),
    };
    let token = read(&current)?.token;
    if !claim_fits(&token.created_at, claim.created_at, token.epoch) {
        return Err(unavailable("read custody incarnation or epoch changed").into());
    }
    let live = current.get_bool("lease_is_live").map_err(unavailable)?;
    let named = stored_exactly(
        claim.replace,
        &token,
        <AgentObservationToken as PartialEq>::eq,
    );
    let takeover = match custody_use(live, named) {
        CustodyUse::Keep => return Ok(current),
        CustodyUse::Acquire => false,
        CustodyUse::AskHolder => {
            match holder_step(member_serving(source, &token.instance_id, session).await?) {
                HolderStep::Keep => return Ok(current),
                HolderStep::Fence => {
                    fence_member(source, &token.instance_id, false, session).await?;
                }
                // Registration is single-use per process incarnation. A
                // restarted process cannot recreate the missing member.
                HolderStep::Absent => {}
            }
            true
        }
    };
    // Early takeover needs to serialize with both members. Ordinary
    // acquisition already has a per-Agent fence and rechecks membership
    // before routing. Writing the member here couples every cold Agent
    // on the same replica to a single transaction lock.
    if takeover {
        fence_member(source, claim.instance, true, session).await?;
    } else {
        let serving = member_serving(source, claim.instance, session).await?;
        if !member_in_state(serving, true) {
            return Err(AcquisitionError::MemberUnavailable);
        }
    }
    let expected_epoch = acquisition_epoch(token.epoch)
        .ok_or_else(|| unavailable("read custody incarnation or epoch changed"))?;
    let previous_refresh = current
        .get_datetime("next_refresh_at")
        .map_err(unavailable)?
        .timestamp_millis();
    let mut acquired = source
        .core
        .observation_rows()
        .find_one_and_update(
            lease_query(&token, cadence(takeover))?,
            vec![doc! {"$set": lease_fields(claim)}],
        )
        .return_document(ReturnDocument::After)
        .projection(doc! {
            "_id": 1, "document_schema_version": 1, "created_at": 1, "instance_id": 1,
            "epoch": 1, "expires_at": 1, "next_refresh_at": 1, "round": 1,
            "lease_write_time": "$$NOW",
        })
        .session(session)
        .await?
        .ok_or_else(|| unavailable("observation acquisition changed"))?;
    let observed = read(&acquired)?;
    let identity = AcquisitionIdentity {
        agent: claim.id.as_str(),
        created_at: claim.created_at,
        holder: claim.instance,
        epoch: expected_epoch,
    };
    let actual = AcquisitionIdentity {
        agent: observed.token.agent_id.as_str(),
        created_at: &observed.token.created_at,
        holder: &observed.token.instance_id,
        epoch: observed.token.epoch,
    };
    let round = acquired.get_str("round").map_err(unavailable)?;
    if !acquisition_postimage(&actual, &identity, round) {
        return Err(unavailable("observation acquisition changed its postimage").into());
    }
    let now = acquired
        .get_datetime("lease_write_time")
        .map_err(unavailable)?
        .timestamp_millis();
    let refresh = acquired
        .get_datetime("next_refresh_at")
        .map_err(unavailable)?
        .timestamp_millis();
    if !acquisition_clock(now, previous_refresh, observed.expires, refresh, LEASE_MS) {
        return Err(unavailable("observation acquisition changed its clock bounds").into());
    }
    acquired.remove("lease_write_time");
    Ok(acquired)
}

// formal: blocked — Insert the empty lease of this Agent and mark it as ended. | MongoDB driver and BSON document | The stored lease has no mark; only the returned one is marked as ended. | observation_acquisition::a_first_lease_starts_empty
async fn create<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    claim: ObservationClaim<'_>,
    session: &mut ClientSession,
) -> Result<Document, AcquisitionError> {
    let mut empty = empty_lease(claim);
    let rows = source.core.observation_rows();
    rows.insert_one(&empty).session(session).await?;
    empty.insert("lease_is_live", false);
    Ok(empty)
}

// formal: blocked — Build a lease that has ended and was never refreshed. | BSON document | Only the supplied names vary. observation_acquisition::a_named_lease_is_never_created_again and observation_acquisition::a_member_that_does_not_serve_gets_no_custody check that the seed grants no lease. | observation_acquisition::a_first_lease_starts_empty
fn empty_lease(claim: ObservationClaim<'_>) -> Document {
    doc! {
        "_id": claim.id.as_str(), "document_schema_version": 1_i64,
        "created_at": claim.created_at, "instance_id": claim.instance, "epoch": 0_i64,
        "expires_at": DateTime::from_millis(0),
        "next_refresh_at": DateTime::from_millis(0), "round": "",
    }
}

// formal: blocked — Select the exact lease that was read, at the moment that its cadence allows. | BSON document | Decided by agent_observation_lease::acquisition::rules::cadence. Each cadence has one fixed server expression. | observation_acquisition::an_ended_lease_goes_to_the_new_member
fn lease_query(
    token: &AgentObservationToken,
    cadence: Cadence,
) -> Result<Document, AgentReadError> {
    let refresh = doc! {"$lte": ["$next_refresh_at", {"$add": ["$$NOW", LEASE_MS]}]};
    let moment = match cadence {
        Cadence::Refresh => refresh,
        Cadence::RefreshAfterEnd => {
            doc! {"$and": [refresh, {"$lte": ["$expires_at", "$$NOW"]}]}
        }
    };
    let mut query = filter(token)?;
    query.insert("$expr", moment);
    Ok(query)
}

// formal: blocked — Name the new holder, count the epoch and start the lease at the server's time. | BSON document | The returned identity and cleared round are checked by acquisition_postimage. | observation_acquisition::an_ended_lease_goes_to_the_new_member
fn lease_fields(claim: ObservationClaim<'_>) -> Document {
    let next_refresh = doc! {"$ifNull": ["$next_refresh_at", "$$NOW"]};
    doc! {
        "document_schema_version": 1_i64,
        "created_at": claim.created_at,
        "instance_id": claim.instance,
        "epoch": {"$add": [{"$ifNull": ["$epoch", 0_i64]}, 1_i64]},
        "expires_at": {"$add": ["$$NOW", LEASE_MS]},
        "next_refresh_at": {"$max": [next_refresh, {"$add": ["$$NOW", 1000_i64]}]},
        "round": "",
    }
}

// formal: core — Say whether a registered member serves reads now, or that it is not registered. | MongoDB driver and the member reader of the application | The server compares the end of the registration. Also decided by agent_observation_lease::acquisition::rules::protocol_supported. | agent_observation_lease::acquisition::rules::observer_serves
async fn member_serving<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    instance: &str,
    session: &mut ClientSession,
) -> Result<Option<bool>, AcquisitionError> {
    let mut rows = source
        .core
        .named_rows(source.members)
        .aggregate([
            doc! {"$match": {"_id": instance}},
            doc! {"$set": {"member_is_live": {"$gt": ["$expires_at", "$$NOW"]}}},
        ])
        .session(&mut *session)
        .await?;
    let Some(row) = rows.next(session).await.transpose()? else {
        return Ok(None);
    };
    let member = (source.read_member)(&row).map_err(unavailable)?;
    if !protocol_supported(member.protocol, PROTOCOL_VERSION) {
        return Err(unavailable("incompatible observation member").into());
    }
    let live = row.get_bool("member_is_live").map_err(unavailable)?;
    Ok(Some(observer_serves(live, member.draining)))
}

// formal: core — Fence a member only in the state that this takeover needs. | MongoDB driver | Read the state, then write the row under the same condition, so that a change between them aborts the transaction. Also decided by agent_observation_lease::acquisition::rules::member_in_state, agent_observation_lease::acquisition::rules::member_fenced. | agent_observation_lease::acquisition::rules::member_fence
async fn fence_member<S: Sync>(
    source: &AcquisitionSource<'_, S>,
    instance: &str,
    serving: bool,
    session: &mut ClientSession,
) -> Result<(), AcquisitionError> {
    if !member_in_state(member_serving(source, instance, session).await?, serving) {
        return Err(AcquisitionError::MemberUnavailable);
    }
    let (fence, operation) = member_fence(serving);
    let session_id = session.id().clone();
    let members = source.core.named_rows(source.members);
    let update = members
        .update_one(
            fence_query(instance, fence),
            doc! {"$inc": {"effect_revision": 1_i64}},
        )
        .session(session);
    let write = Box::pin(async move { update.await });
    let observe = source.observe_member_write;
    let written = observe(source.store, operation, instance, &session_id, write).await?;
    if !member_fenced(written.matched_count) {
        return Err(AcquisitionError::MemberUnavailable);
    }
    Ok(())
}

// formal: blocked — Select the member row while it is still in the state of its fence. | BSON document | Decided by agent_observation_lease::acquisition::rules::member_fence. Each fence has one fixed server expression. | observation_acquisition::a_takeover_fences_both_members
fn fence_query(instance: &str, fence: MemberFence) -> Document {
    let state = match fence {
        MemberFence::Destination => doc! {"$and": [
            {"$eq": ["$draining", false]}, {"$gt": ["$expires_at", "$$NOW"]}
        ]},
        MemberFence::Source => doc! {"$or": [
            {"$eq": ["$draining", true]}, {"$lte": ["$expires_at", "$$NOW"]}
        ]},
    };
    doc! {"_id": instance, "protocol": i64::from(PROTOCOL_VERSION), "$expr": state}
}
