//! The session of each Create Phase C attempt, reserved on the parent under
//! the operation's live custody before its transaction starts. A refused
//! attempt whose abort is unconfirmed may still hold the parent with part of
//! its roster staged, so no later attempt starts a transaction while that
//! record is unresolved:
//! - without the operation's custody an attempt starts nothing: reads alone
//!   classify a settled terminal receipt, and an unsettled parent that still
//!   carries a record is withheld;
//! - with custody, an attempt ends only the recorded session of the same
//!   operation under the same or an older custody, and only when that
//!   attempt is not running in this process, then proves the parent free
//!   with a bounded nontransactional write to it;
//! - an attempt is registered as running before its reservation write, so
//!   no observer in this process ends its session while the reply is
//!   outstanding;
//! - a reserving attempt rereads its exact record under its live custody and
//!   original deadline immediately before its transaction starts, so a
//!   replaced or superseded starter never starts one. The check inside the
//!   transaction remains the definitive guard.
use super::unavailable;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_prior_session_action, create_prior_session_shape, create_publication_guard,
    create_replay_outcome, create_replay_start, create_reservation_recovery,
    create_reservation_write, create_unmatched_reservation, CreatePriorSessionAction,
    CreatePriorSessionObservation, CreatePublicationAttempt, CreatePublicationGuard,
    CreatePublicationGuardStep, CreateReplayCustody, CreateReplayOutcome, CreateReplayRead,
    CreateReplayStart, CreateReservationRecovery, CreateReservationWrite,
    CreateUnmatchedReservation,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::SandboxStoreError;
use mongodb::bson::{doc, oid::ObjectId, spec::BinarySubtype, Bson, Document};
use mongodb::options::{ReadConcern, WriteConcern};
use mongodb::ClientSession;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

/// The parent field naming the Phase C attempt that may hold the parent.
pub(in crate::store) const PUBLICATION_SESSION: &str = "op_create_publication_session";
/// A write to a parent another transaction holds waits for that
/// transaction to end; it is bounded so the caller withholds instead.
const HOLD_BOUND: Duration = Duration::from_secs(2);
const WITHHELD: &str =
    "Create publication abort is unconfirmed: an earlier attempt may hold the Sandbox";
const REPLACED: &str = "Create publication reservation or custody changed before its transaction";

/// Reservation tokens of the attempts still running in this process. Such a
/// record belongs to a live attempt, never to one that returned.
static RUNNING: LazyLock<Mutex<HashSet<ObjectId>>> = LazyLock::new(Mutex::default);

fn running_attempts<T>(
    access: impl FnOnce(&mut HashSet<ObjectId>) -> T,
) -> Result<T, SandboxStoreError> {
    let registry: &Mutex<HashSet<ObjectId>> = &RUNNING;
    #[cfg(test)]
    let test_registry = tests::RUNNING_OVERRIDE.try_with(std::sync::Arc::clone).ok();
    #[cfg(test)]
    let registry = test_registry.as_deref().unwrap_or(registry);
    let mut running = registry.lock().map_err(|_| {
        SandboxStoreError::Unavailable(
            "Create publication running-attempt registry poisoned".into(),
        )
    })?;
    Ok(access(&mut running))
}

/// The recorded session of one Phase C attempt holding the reservation,
/// registered as running until the attempt drops it.
pub(super) struct PublicationSession {
    record: Document,
    token: ObjectId,
}

impl PublicationSession {
    fn running(record: Document) -> Result<Self, SandboxStoreError> {
        let token = record
            .get_object_id("token")
            .map_err(|_| invalid_reservation())?;
        running_attempts(|running| running.insert(token))?;
        Ok(Self { record, token })
    }

    /// Check the exact reservation held by the parent in this transaction's snapshot.
    // formal: blocked — Pass the original reservation and the snapshot document to the publication guard. | BSON field access | fenced_timeout::create_terminal_store_rules::create_publication_guard | store::native_prepared::adoption::publication::publication_session::tests::transaction_snapshot_requires_the_original_reservation_document
    pub(super) fn snapshot_guard(&self, parent: Option<&Document>) -> CreatePublicationGuardStep {
        create_publication_guard(
            CreatePublicationGuard::InSnapshot {
                expected: &self.record,
                observed: parent.and_then(|row| row.get_document(PUBLICATION_SESSION).ok()),
            },
            same_publication_reservation,
        )
    }
}

// formal: blocked — Compare both complete reservation documents, including the token. | BSON Document equality | fenced_timeout::create_terminal_store_rules::create_publication_guard | store::native_prepared::adoption::publication::publication_session::tests::transaction_snapshot_requires_the_original_reservation_document
fn same_publication_reservation(expected: &Document, observed: &Document) -> bool {
    expected == observed
}

impl Drop for PublicationSession {
    fn drop(&mut self) {
        if let Err(error) = running_attempts(|running| running.remove(&self.token)) {
            tracing::warn!(%error, "Create publication running attempt could not be unregistered");
        }
    }
}

/// What a Phase C attempt may do, decided before any transaction.
pub(super) enum Reservation {
    /// The attempt holds the parent and may start its transaction.
    Reserved(PublicationSession),
    /// The operation's custody is gone; reads alone classified its outcome.
    Settled(Confirmed<()>),
}

fn signed(value: u64) -> Result<i64, SandboxStoreError> {
    i64::try_from(value).map_err(|_| SandboxStoreError::Corrupt("fence exceeds i64".into()))
}

impl MongoSandboxStore {
    /// Record this attempt under the current operation custody before its
    /// transaction starts. An earlier attempt's record is replaced only
    /// after its session is ended and by a write to the parent, which cannot
    /// apply while that attempt's transaction still holds it.
    pub(super) async fn reserve_publication(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        replay: &Document,
    ) -> Result<Reservation, SandboxStoreError> {
        // Registered as running before the record can become visible: an
        // observer in this process never ends a session whose attempt is
        // still waiting for its reservation reply. A missed or failed write
        // drops the registration with the attempt.
        let attempt = PublicationSession::running(doc! {
            "op_id": &ctx.lease.op_id,
            "op_fence": signed(ctx.lease.op_fence)?,
            "deadline_at_ms": ctx.lease.deadline_at_ms,
            "owner_member": &ctx.lease.owner_member,
            "owner_epoch": signed(ctx.owner_epoch)?,
            "token": ObjectId::new(),
            "lsid": session.id().clone(),
        })?;
        let id = ctx.sandbox_id.as_str();
        let authority = live_custody(ctx)?;
        // The earlier record is read from the row this custody qualifies.
        let Some(row) = self
            .sandboxes
            .find_one(authority.clone())
            .projection(doc! {PUBLICATION_SESSION: 1})
            .session(&mut *session)
            .await
            .map_err(unavailable)?
        else {
            let settled = self.settled_publication(ctx, session, replay).await?;
            return Ok(Reservation::Settled(settled));
        };
        let earlier = match row.get(PUBLICATION_SESSION) {
            None => None,
            Some(Bson::Document(earlier)) => Some(earlier.clone()),
            Some(_) => return Err(invalid_reservation()),
        };
        let reserved = match &earlier {
            None => doc! {PUBLICATION_SESSION: {"$exists": false}},
            Some(earlier) => {
                let lsid = earlier
                    .get_document("lsid")
                    .map_err(|_| invalid_reservation())?;
                let uuid_width = match lsid.get("id") {
                    Some(Bson::Binary(id)) if id.subtype == BinarySubtype::Uuid => {
                        Some(id.bytes.len())
                    }
                    _ => None,
                };
                if !create_prior_session_shape(lsid.len(), uuid_width) {
                    return Err(invalid_reservation());
                }
                // Only a returned attempt of this operation is ever ended.
                let recoverable = recoverable(ctx, earlier)?;
                let action =
                    create_prior_session_action(CreatePriorSessionObservation::Authority {
                        recoverable,
                        different_session: (recoverable && lsid != session.id()).then_some(lsid),
                    });
                let action = match action {
                    CreatePriorSessionAction::End(prior) => {
                        let ended = self.end_publication_session(id, prior).await;
                        create_prior_session_action(CreatePriorSessionObservation::Ended(ended))
                    }
                    action => action,
                };
                if action != CreatePriorSessionAction::Replace {
                    return Err(SandboxStoreError::Unavailable(WITHHELD.into()));
                }
                doc! {PUBLICATION_SESSION: earlier.clone()}
            }
        };
        let filter = doc! {"$and": [authority.clone(), reserved]};
        let recorded = self
            .sandboxes
            .find_one_and_update(
                filter,
                doc! {"$set": {PUBLICATION_SESSION: &attempt.record}},
            )
            .max_time(HOLD_BOUND)
            .write_concern(WriteConcern::majority())
            .session(&mut *session)
            .await;
        #[cfg(test)]
        tests::reserved(ctx).await;
        match create_reservation_write(recorded) {
            CreateReservationWrite::Reserved => Ok(Reservation::Reserved(attempt)),
            // Custody lost meanwhile is classified by reads alone; a replaced
            // record under intact custody is withheld.
            CreateReservationWrite::ReadCustody => {
                let live = self.authorized(&authority, session).await?;
                match create_unmatched_reservation(live) {
                    CreateUnmatchedReservation::ReadTerminal => {
                        let settled = self.settled_publication(ctx, session, replay).await?;
                        Ok(Reservation::Settled(settled))
                    }
                    CreateUnmatchedReservation::Withhold => {
                        Err(SandboxStoreError::Unavailable(WITHHELD.into()))
                    }
                }
            }
            CreateReservationWrite::Failed(error) => {
                tracing::warn!(
                    sandbox_id = %id,
                    held = earlier.is_some(),
                    %error,
                    "Create publication withheld: an earlier attempt may hold the Sandbox"
                );
                Err(SandboxStoreError::Unavailable(WITHHELD.into()))
            }
        }
    }

    /// The reservation-to-start interval ends here: the attempt starts its
    /// transaction only while the parent still names its exact record under
    /// the operation's live custody and original deadline. An unchanged
    /// record after the lease lapsed or custody moved starts nothing.
    pub(super) async fn confirm_reservation(
        &self,
        ctx: &OperationContext,
        recorded: &PublicationSession,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        #[cfg(test)]
        tests::interval(ctx).await;
        let marker = doc! {"_id": ctx.sandbox_id.as_str(), PUBLICATION_SESSION: &recorded.record};
        let filter = doc! {"$and": [live_custody(ctx)?, marker]};
        let held = self
            .sandboxes
            .find_one(filter)
            .projection(doc! {"_id": 1})
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let guard = CreatePublicationGuard::BeforeStart {
            held_under_live_custody: held.is_some(),
        };
        if create_publication_guard(guard, same_publication_reservation)
            == CreatePublicationGuardStep::Start
        {
            Ok(())
        } else {
            Err(SandboxStoreError::Unavailable(REPLACED.into()))
        }
    }

    /// Without the operation's custody no transaction starts. Reads alone
    /// classify the attempt as the terminal guard would: another fence is
    /// stale, the identical receipt replays and another receipt at this
    /// fence supersedes it. An unsettled parent that still carries a record
    /// is withheld; one without a record is superseded.
    // formal: blocked — Decode the first read before selecting a receipt lookup, then verify the second read's own custody. | Async MongoDB and BSON | fenced_timeout::create_terminal_store_rules::create_replay_start and fenced_timeout::create_terminal_store_rules::create_replay_outcome | settled_create_validates_the_lease_on_the_receipt_matching_read
    async fn settled_publication(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        replay: &Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let fence = signed(ctx.lease.op_fence)?;
        let projection = doc! {
            "op_lease": 1,
            "op_terminal_result": 1,
            PUBLICATION_SESSION: 1,
        };
        let row = self
            .sandboxes
            .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
            .projection(projection.clone())
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let (lease_fence, terminal_fence, holds_reservation) = match row {
            Some(row) => {
                let lease_fence = crate::store::work_schema::sandbox_operation_lease(&row)?
                    .map(|lease| signed(lease.op_fence))
                    .transpose()?;
                let terminal_fence =
                    crate::store::work_schema::sandbox_terminal_receipt_fence(&row)?;
                (
                    lease_fence,
                    terminal_fence,
                    row.contains_key(PUBLICATION_SESSION),
                )
            }
            None => (None, None, false),
        };
        match create_replay_start(fence, lease_fence) {
            CreateReplayStart::Superseded => return Ok(Confirmed::Superseded),
            CreateReplayStart::StaleFence => return Ok(Confirmed::StaleFence),
            CreateReplayStart::ReadReceipt => {}
        }
        #[cfg(test)]
        tests::before_settled_replay(ctx).await;
        let replayed = self
            .sandboxes
            .find_one(replay.clone())
            .projection(projection)
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let observed_lease;
        let read = if let Some(row) = replayed {
            // The matching read can see a later version of the parent.
            observed_lease = crate::store::work_schema::sandbox_operation_lease(&row)?;
            match observed_lease.as_ref() {
                Some(lease) => CreateReplayRead::Match {
                    lease: replay_custody(lease),
                    terminal_fence: crate::store::work_schema::sandbox_terminal_receipt_fence(
                        &row,
                    )?,
                },
                None => CreateReplayRead::MissingLease,
            }
        } else {
            CreateReplayRead::Miss {
                terminal_fence,
                holds_reservation,
            }
        };
        match create_replay_outcome(replay_custody(&ctx.lease), read) {
            CreateReplayOutcome::Replayed => Ok(Confirmed::Replayed(())),
            CreateReplayOutcome::Superseded => Ok(Confirmed::Superseded),
            CreateReplayOutcome::Withheld => Err(SandboxStoreError::Unavailable(WITHHELD.into())),
            CreateReplayOutcome::Corrupt => Err(invalid_terminal_custody()),
        }
    }

    /// Remove this attempt's record once its transaction is known to have
    /// ended. A record left in place is ended and replaced by a later
    /// attempt, never ignored.
    pub(super) async fn clear_publication_session(
        &self,
        ctx: &OperationContext,
        recorded: &PublicationSession,
    ) {
        #[cfg(test)]
        tests::before_clear(ctx).await;
        let filter = doc! {"_id": ctx.sandbox_id.as_str(), PUBLICATION_SESSION: &recorded.record};
        let cleared = self
            .sandboxes
            .find_one_and_update(filter, doc! {"$unset": {PUBLICATION_SESSION: ""}})
            .max_time(HOLD_BOUND)
            .write_concern(WriteConcern::majority())
            .await;
        if let Err(error) = cleared {
            tracing::warn!(
                sandbox_id = %ctx.sandbox_id.as_str(),
                %error,
                "Create publication session record was not cleared"
            );
        }
    }

    /// The operation still holds the custody the terminal guard requires.
    async fn authorized(
        &self,
        authority: &Document,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        let row = self
            .sandboxes
            .find_one(authority.clone())
            .projection(doc! {"_id": 1})
            .session(session)
            .await
            .map_err(unavailable)?;
        Ok(row.is_some())
    }

    /// End an earlier attempt's session on the server. Returns whether the
    /// server confirmed it; the parent write that follows proves the rest.
    async fn end_publication_session(&self, id: &str, lsid: &Document) -> bool {
        let admin = self.client.database("admin");
        let ended = admin.run_command(doc! {"killSessions": [lsid.clone()]});
        match tokio::time::timeout(HOLD_BOUND, ended).await {
            Ok(Ok(_)) => true,
            Ok(Err(error)) => {
                tracing::warn!(sandbox_id = %id, %error, "earlier Create publication session was not ended");
                false
            }
            Err(_) => {
                tracing::warn!(sandbox_id = %id, "ending the earlier Create publication session timed out");
                false
            }
        }
    }
}

/// The operation's live custody: status, phase, owner, epoch, fence,
/// generation and an unexpired lease, inside the original deadline.
fn live_custody(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    let custody = crate::store::work_schema::sandbox_phase_filter(
        "provisioning",
        ctx,
        ctx.lease.phase,
        true,
    )?;
    let deadline = doc! {"$expr": {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]}};
    Ok(doc! {"$and": [custody, deadline]})
}

/// The earlier record names this operation and deadline under this custody
/// or an older one, and its attempt is not running in this process: it
/// returned, possibly with its abort unconfirmed, or its process lost the
/// custody this attempt holds. Any other record is never ended.
// formal: blocked — Decode the original reservation and consult the local registry only when the recovery plan requires it. | BSON and mutex | fenced_timeout::create_terminal_store_rules::create_reservation_recovery | an_observer_never_ends_a_session_whose_reservation_reply_is_outstanding
fn recoverable(ctx: &OperationContext, earlier: &Document) -> Result<bool, SandboxStoreError> {
    let (fence, epoch) = (signed(ctx.lease.op_fence)?, signed(ctx.owner_epoch)?);
    let earlier_fence = earlier
        .get_i64("op_fence")
        .map_err(|_| invalid_reservation())?;
    let earlier_epoch = earlier
        .get_i64("owner_epoch")
        .map_err(|_| invalid_reservation())?;
    let member = earlier
        .get_str("owner_member")
        .map_err(|_| invalid_reservation())?;
    let operation = earlier
        .get_str("op_id")
        .map_err(|_| invalid_reservation())?;
    let deadline = earlier
        .get_i64("deadline_at_ms")
        .map_err(|_| invalid_reservation())?;
    let token = earlier
        .get_object_id("token")
        .map_err(|_| invalid_reservation())?;
    let current = CreatePublicationAttempt {
        operation: &ctx.lease.op_id,
        member: &ctx.lease.owner_member,
        fence,
        epoch,
        deadline_ms: ctx.lease.deadline_at_ms,
    };
    let earlier = CreatePublicationAttempt {
        operation,
        member,
        fence: earlier_fence,
        epoch: earlier_epoch,
        deadline_ms: deadline,
    };
    match create_reservation_recovery(current, earlier, None) {
        CreateReservationRecovery::Invalid => Err(invalid_reservation()),
        CreateReservationRecovery::Withhold => Ok(false),
        CreateReservationRecovery::Recover => Ok(true),
        CreateReservationRecovery::CheckRunning => {
            let running = running_attempts(|running| running.contains(&token))?;
            Ok(matches!(
                create_reservation_recovery(current, earlier, Some(running)),
                CreateReservationRecovery::Recover
            ))
        }
    }
}

fn invalid_reservation() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid Create publication session reservation".into())
}

// formal: no decision — Borrow the exact five lease fields checked at terminal readback.
fn replay_custody(lease: &ActiveOpLease) -> CreateReplayCustody<'_> {
    CreateReplayCustody {
        operation: &lease.op_id,
        kind: lease.op_kind,
        owner: &lease.owner_member,
        fence: lease.op_fence,
        phase: lease.phase,
    }
}

// formal: no decision — Construct the existing error for inconsistent terminal custody.
fn invalid_terminal_custody() -> SandboxStoreError {
    SandboxStoreError::Corrupt("settled Create replay disagrees with operation custody".into())
}

#[cfg(test)]
#[path = "publication_session_tests.rs"]
mod tests;
