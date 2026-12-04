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
use mongodb::bson::{doc, oid::ObjectId, Bson, Document};
use mongodb::options::{ReadConcern, WriteConcern};
use mongodb::ClientSession;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, PoisonError};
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

fn running_attempts() -> std::sync::MutexGuard<'static, HashSet<ObjectId>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The recorded session of one Phase C attempt holding the reservation,
/// registered as running until the attempt drops it.
pub(super) struct PublicationSession(Document);

impl PublicationSession {
    fn running(record: Document) -> Self {
        if let Ok(token) = record.get_object_id("token") {
            running_attempts().insert(token);
        }
        Self(record)
    }

    /// The parent, read inside the attempt's transaction, still holds this
    /// exact reservation, token included.
    pub(super) fn holds(&self, parent: Option<&Document>) -> bool {
        parent.and_then(|row| row.get_document(PUBLICATION_SESSION).ok()) == Some(&self.0)
    }
}

impl Drop for PublicationSession {
    fn drop(&mut self) {
        if let Ok(token) = self.0.get_object_id("token") {
            running_attempts().remove(&token);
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
        });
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
        let earlier = row.get_document(PUBLICATION_SESSION).ok().cloned();
        let reserved = match &earlier {
            None => doc! {PUBLICATION_SESSION: {"$exists": false}},
            Some(earlier) => {
                // Only a returned attempt of this operation is ever ended.
                if !recoverable(ctx, earlier)? {
                    return Err(SandboxStoreError::Unavailable(WITHHELD.into()));
                }
                if earlier.get_document("lsid").ok() != Some(session.id())
                    && !self.end_publication_session(id, earlier).await
                {
                    return Err(SandboxStoreError::Unavailable(WITHHELD.into()));
                }
                doc! {PUBLICATION_SESSION: earlier.clone()}
            }
        };
        let filter = doc! {"$and": [authority.clone(), reserved]};
        let recorded = self
            .sandboxes
            .find_one_and_update(filter, doc! {"$set": {PUBLICATION_SESSION: &attempt.0}})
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
        let marker = doc! {"_id": ctx.sandbox_id.as_str(), PUBLICATION_SESSION: &recorded.0};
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
            "op_lease.op_fence": 1,
            "op_terminal_result.op_fence": 1,
            PUBLICATION_SESSION: 1,
        };
        let row = self
            .sandboxes
            .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
            .projection(projection)
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(Confirmed::Superseded);
        };
        let fence_of = |field: &str| match row.get_document(field) {
            Ok(value) => match value.get("op_fence") {
                Some(Bson::Int32(fence)) => Ok(Some(i64::from(*fence))),
                Some(Bson::Int64(fence)) => Ok(Some(*fence)),
                _ => Err(SandboxStoreError::Corrupt(format!("invalid {field} fence"))),
            },
            Err(_) => Ok(None),
        };
        match fence_of("op_lease")? {
            None => return Ok(Confirmed::Superseded),
            Some(stored) if stored != fence => return Ok(Confirmed::StaleFence),
            Some(_) => {}
        }
        let replayed = self
            .sandboxes
            .find_one(replay.clone())
            .projection(doc! {"_id": 1})
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        if replayed.is_some() {
            return Ok(Confirmed::Replayed(()));
        }
        if fence_of("op_terminal_result")? != Some(fence) && row.contains_key(PUBLICATION_SESSION) {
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
        let filter = doc! {"_id": ctx.sandbox_id.as_str(), PUBLICATION_SESSION: &recorded.0};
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
    async fn end_publication_session(&self, id: &str, earlier: &Document) -> bool {
        let Ok(lsid) = earlier.get_document("lsid") else {
            return false;
        };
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
    let custody = match earlier.get_i64("op_fence") {
        Ok(earlier_fence) if earlier_fence < fence => true,
        Ok(earlier_fence) if earlier_fence == fence => {
            earlier.get_str("owner_member").ok() == Some(ctx.lease.owner_member.as_str())
                && earlier
                    .get_i64("owner_epoch")
                    .is_ok_and(|earlier| earlier <= epoch)
        }
        _ => false,
    };
    let returned = earlier
        .get_object_id("token")
        .is_ok_and(|token| !running_attempts().contains(&token));
    Ok(custody
        && returned
        && earlier.get_str("op_id").ok() == Some(ctx.lease.op_id.as_str())
        && earlier.get_i64("deadline_at_ms").ok() == Some(ctx.lease.deadline_at_ms))
}

#[cfg(test)]
#[path = "publication_session_tests.rs"]
mod tests;
