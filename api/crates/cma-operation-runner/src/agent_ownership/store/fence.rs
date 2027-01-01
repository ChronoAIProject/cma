//! Fence the exact owners of one effect inside the caller's transaction.

use super::{admission::MemberWriteError, settlement::settle_failure, *};
use crate::agent_ownership::{
    acquisition_ops::owner_write_matched, acquisition_rules::owner_fence_holds,
    member_session_rules::missing_member_permit,
};
use mongodb::error::{Error, ErrorKind, WriteFailure};

/// Preserve driver labels until the owning transaction decides whether it can retry.
pub enum FenceError<E> {
    Domain(E),
    Driver(Error),
}

/// Keep a failed read apart from a refused or failed fence.
pub enum ObservedFenceError<E> {
    Read(Error),
    Fence(FenceError<E>),
}

impl<E> From<FenceError<E>> for ObservedFenceError<E> {
    // formal: no decision — Keep the refused or failed fence.
    fn from(error: FenceError<E>) -> Self {
        Self::Fence(error)
    }
}

impl<E: MemberWriteError> FenceError<E> {
    /// Callers without their own bounded retry keep the historical classification.
    // formal: core — Keep a domain error and classify a driver error by fence_write_error. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
    pub fn into_store(self) -> E {
        match self {
            Self::Domain(error) => error,
            Self::Driver(error) => fence_write_error(error),
        }
    }
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    /// The driver aborts a dropped session only after its transaction's first
    /// command has returned. A caller cancelled while a first-command write is
    /// in flight would leave that write's locks on the server until the session
    /// is reused or the transaction lifetime expires (#3189). On the member row
    /// that would block every effect fence of this instance. Reading first
    /// strands at most a lock-free snapshot; the driver aborts any later drop.
    // formal: no decision — Read the member row as the first command of the transaction.
    pub async fn open_with_read(
        &self,
        instance: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<()> {
        self.members
            .find_one(doc! {"_id": instance})
            .projection(doc! {"_id": 1})
            .session(session)
            .await
            .map(|_| ())
    }

    /// Fence the exact owner in the caller's effect transaction so takeover conflicts with publication.
    // formal: core — Fence one owner and return a failed first read as a driver error. | MongoDB driver | The writes conflict with a takeover in the same transaction. | agent_ownership::acquisition_rules::owner_fence_holds
    pub async fn fence_transaction_typed(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), FenceError<S::StoreError>> {
        self.fence_owners(std::slice::from_ref(token), session, FenceError::Driver)
            .await
    }

    /// A write in the effect's own transaction creates a conflict with takeover.
    /// A preceding read, even a majority read, would leave a TOCTOU gap.
    /// The caller names the error of the read that precedes the first write.
    // formal: core — Fence the member, then every exact owner, and refuse unless all of them matched. | MongoDB driver | The writes conflict with a takeover in the same transaction. The missing permit diagnostic uses agent_ownership::member_session_rules::missing_member_permit. | agent_ownership::acquisition_rules::owner_fence_holds
    pub async fn fence_owners<E: From<FenceError<S::StoreError>>>(
        &self,
        tokens: &[OwnershipToken],
        session: &mut ClientSession,
        unread: impl Fn(Error) -> E,
    ) -> Result<(), E> {
        let token = tokens
            .first()
            .ok_or(FenceError::Domain(S::StoreError::conflict()))?;
        let write_error = |phase, error: Error| {
            if matches!(error.kind.as_ref(),
                ErrorKind::Command(command) if command.code == 112)
                || matches!(error.kind.as_ref(),
                    ErrorKind::Write(WriteFailure::WriteError(write)) if write.code == 112)
            {
                tracing::warn!(agent_id = %token.agent_id, owner_epoch = token.epoch, phase,
                    driver_code = 112, "Agent ownership fence write conflict");
            }
            FenceError::Driver(error)
        };
        let target = token.instance_id.as_str();
        let live = doc! {
            "_id": target, "draining": false, "protocol": i64::from(PROTOCOL_VERSION),
            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        };
        let current = if self.local_effect(target) {
            // The first operation is still read-only. Withdrawal writes each
            // owner in the closing transaction, conflicting with the CAS below.
            self.members
                .find_one(live)
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(&unread)?
                .map_or(0, |_| 1)
        } else {
            // A remote member may still be using the earlier drain protocol.
            self.open_with_read(target, session)
                .await
                .map_err(&unread)?;
            let operation = admission::PUBLISH_CONNECTION_DEADLINE
                .try_with(|_| "publish_connection")
                .unwrap_or("agent_effect");
            let needed = self.uses_member_admission(target);
            let held = needed.then(|| S::is_admitted_for(session.id(), target));
            if missing_member_permit(needed, held.unwrap_or(false)) {
                tracing::error!(target: "cma_member_write", agent_id = %token.agent_id,
                    target_member = %target, owner_epoch = token.epoch, operation,
                    "Unadmitted manager member fence write");
            }
            let write = MemberWrite {
                operation,
                member: target,
                prior_member: None,
                owner: Some(token),
            };
            let trace = S::trace_write(write, session.id());
            let update = self
                .members
                .update_one(live, doc! {"$inc": {"effect_revision": 1_i64}})
                .session(&mut *session);
            S::observe_write(trace, update, |result| result.matched_count)
                .await
                .map_err(|error| write_error("manager_member", error))?
                .matched_count
        };
        if !owner_write_matched(current) {
            S::record_fence_refusal(FenceRefusal::ManagerMember);
            return Err(FenceError::Domain(S::StoreError::conflict()).into());
        }
        let update = doc! {"$inc": {"effect_revision": 1_i64}};
        let invalid = |_| FenceError::Domain(S::StoreError::conflict());
        let result = if tokens.len() == 1 {
            self.owners
                .update_one(token_filter(token).map_err(invalid)?, update)
                .session(&mut *session)
                .await
        } else {
            self.owners
                .update_many(
                    renewal_batch::owner_filter(tokens).map_err(invalid)?,
                    update,
                )
                .session(&mut *session)
                .await
        }
        .map_err(|error| write_error("agent_owner", error))?;
        if owner_fence_holds(result.matched_count, tokens.len()) {
            Ok(())
        } else {
            S::record_fence_refusal(FenceRefusal::AgentOwner);
            Err(FenceError::Domain(S::StoreError::conflict()).into())
        }
    }

    // formal: core — Require the live member and the exact owner in the transaction snapshot. | MongoDB driver | The driver supplies the row. | agent_ownership::acquisition_ops::owner_write_matched
    pub async fn check_in_session(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), FenceError<S::StoreError>> {
        let member = self
            .members
            .find_one(doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        if !owner_write_matched(member.map_or(0, |_| 1)) {
            return Err(FenceError::Domain(S::StoreError::conflict()));
        }
        let owner = self
            .owners
            .find_one(
                token_filter(token).map_err(|_| FenceError::Domain(S::StoreError::conflict()))?,
            )
            .projection(doc! {"_id": 1})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        if !owner_write_matched(owner.map_or(0, |_| 1)) {
            return Err(FenceError::Domain(S::StoreError::conflict()));
        }
        Ok(())
    }
}

/// This only classifies writes inside an uncommitted effect transaction. A
/// transient transaction error proves abort; commit uncertainty never does.
// formal: core — Report a known abort as a conflict and every other failure as unavailable. | MongoDB driver | The kit tells a known abort from an unknown commit. | agent_ownership::acquisition_rules::attempt_step
pub fn fence_write_error<E: MemberWriteError>(error: Error) -> E {
    match settle_failure(error) {
        Ok(_) => E::conflict(),
        Err(error) => E::unavailable(error.to_string()),
    }
}

/// The kit lets an unknown commit label win over a transient-abort label.
// formal: no decision — Ask the kit whether the driver labelled a known abort.
pub fn known_aborted(error: &Error) -> bool {
    is_transient(error)
}
