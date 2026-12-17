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

    /// The parent, read inside the attempt's transaction, still holds this
    /// exact reservation, token included.
    pub(super) fn holds(&self, parent: Option<&Document>) -> bool {
        parent.and_then(|row| row.get_document(PUBLICATION_SESSION).ok()) == Some(&self.record)
    }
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
                if lsid.len() != 1
                    || !matches!(lsid.get("id"), Some(Bson::Binary(id))
                        if id.subtype == BinarySubtype::Uuid && id.bytes.len() == 16)
                {
                    return Err(invalid_reservation());
                }
                // Only a returned attempt of this operation is ever ended.
                if !recoverable(ctx, earlier)? {
                    return Err(SandboxStoreError::Unavailable(WITHHELD.into()));
                }
                if lsid != session.id() && !self.end_publication_session(id, lsid).await {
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
        match recorded {
            Ok(Some(_)) => Ok(Reservation::Reserved(attempt)),
            // Custody lost meanwhile is classified by reads alone; a replaced
            // record under intact custody is withheld.
            Ok(None) if !self.authorized(&authority, session).await? => {
                let settled = self.settled_publication(ctx, session, replay).await?;
                Ok(Reservation::Settled(settled))
            }
            Ok(None) => Err(SandboxStoreError::Unavailable(WITHHELD.into())),
            Err(error) => {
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
        held.map(|_| ())
            .ok_or_else(|| SandboxStoreError::Unavailable(REPLACED.into()))
    }

    /// Without the operation's custody no transaction starts. Reads alone
    /// classify the attempt as the terminal guard would: another fence is
    /// stale, the identical receipt replays and another receipt at this
    /// fence supersedes it. An unsettled parent that still carries a record
    /// is withheld; one without a record is superseded.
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
        let Some(row) = row else {
            return Ok(Confirmed::Superseded);
        };
        let lease_fence = crate::store::work_schema::sandbox_operation_lease(&row)?
            .map(|lease| signed(lease.op_fence))
            .transpose()?;
        let terminal_fence = crate::store::work_schema::sandbox_terminal_receipt_fence(&row)?;
        match lease_fence {
            None => return Ok(Confirmed::Superseded),
            Some(stored) if stored != fence => return Ok(Confirmed::StaleFence),
            Some(_) => {}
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
        if let Some(row) = replayed {
            // The matching read can see a later version of the parent.
            let invalid = || {
                SandboxStoreError::Corrupt(
                    "settled Create replay disagrees with operation custody".into(),
                )
            };
            let lease =
                crate::store::work_schema::sandbox_operation_lease(&row)?.ok_or_else(invalid)?;
            let terminal_fence = crate::store::work_schema::sandbox_terminal_receipt_fence(&row)?;
            if lease.op_id != ctx.lease.op_id
                || lease.op_kind != ctx.lease.op_kind
                || lease.op_fence != ctx.lease.op_fence
                || lease.owner_member != ctx.lease.owner_member
                || lease.phase != ctx.lease.phase
                || terminal_fence != Some(fence)
            {
                return Err(invalid());
            }
            return Ok(Confirmed::Replayed(()));
        }
        if terminal_fence != Some(fence) && row.contains_key(PUBLICATION_SESSION) {
            return Err(SandboxStoreError::Unavailable(WITHHELD.into()));
        }
        Ok(Confirmed::Superseded)
    }

    /// Remove this attempt's record once its transaction is known to have
    /// ended. A record left in place is ended and replaced by a later
    /// attempt, never ignored.
    pub(super) async fn clear_publication_session(
        &self,
        ctx: &OperationContext,
        recorded: &PublicationSession,
    ) {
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
    if earlier_fence <= 0 || earlier_epoch <= 0 || member.is_empty() || operation.is_empty() {
        return Err(invalid_reservation());
    }
    let custody = earlier_fence < fence
        || (earlier_fence == fence && member == ctx.lease.owner_member && earlier_epoch <= epoch);
    Ok(custody
        && !running_attempts(|running| running.contains(&token))?
        && operation == ctx.lease.op_id
        && deadline == ctx.lease.deadline_at_ms)
}

fn invalid_reservation() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid Create publication session reservation".into())
}

#[cfg(test)]
#[path = "publication_session_tests.rs"]
mod tests;
