//! Fence the exact owners of one effect inside the caller's transaction.

use super::{admission::MemberWriteError, *};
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
    fn from(error: FenceError<E>) -> Self {
        Self::Fence(error)
    }
}

impl<E> ObservedFenceError<E> {
    pub fn into_fence_error(self) -> FenceError<E> {
        match self {
            Self::Read(error) => FenceError::Driver(error),
            Self::Fence(error) => error,
        }
    }
}

impl<E: MemberWriteError> FenceError<E> {
    /// Callers without their own bounded retry keep the historical classification.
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
    pub(super) async fn open_with_read(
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
    pub async fn fence_transaction_typed(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), FenceError<S::StoreError>> {
        self.fence_transaction_observed(std::slice::from_ref(token), session)
            .await
            .map_err(ObservedFenceError::into_fence_error)
    }

    /// A write in the effect's own transaction creates a conflict with takeover.
    /// A preceding read, even a majority read, would leave a TOCTOU gap.
    pub async fn fence_transaction_observed(
        &self,
        tokens: &[OwnershipToken],
        session: &mut ClientSession,
    ) -> Result<(), ObservedFenceError<S::StoreError>> {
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
                .map_err(ObservedFenceError::Read)?
                .is_some()
        } else {
            // A remote member may still be using the earlier drain protocol.
            self.open_with_read(target, session)
                .await
                .map_err(ObservedFenceError::Read)?;
            let operation = admission::PUBLISH_CONNECTION_DEADLINE
                .try_with(|_| "publish_connection")
                .unwrap_or("agent_effect");
            if self.uses_member_admission(target) && !S::is_admitted_for(session.id(), target) {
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
                == 1
        };
        if !current {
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
        if result.matched_count == tokens.len() as u64 {
            Ok(())
        } else {
            S::record_fence_refusal(FenceRefusal::AgentOwner);
            Err(FenceError::Domain(S::StoreError::conflict()).into())
        }
    }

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
        if member.is_none() {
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
        if owner.is_none() {
            return Err(FenceError::Domain(S::StoreError::conflict()));
        }
        Ok(())
    }
}

/// This only classifies writes inside an uncommitted effect transaction. A
/// transient transaction error proves abort; commit uncertainty never does.
pub fn fence_write_error<E: MemberWriteError>(error: Error) -> E {
    if known_aborted(&error) {
        E::conflict()
    } else {
        E::unavailable(error.to_string())
    }
}

/// The kit lets an unknown commit label win over a transient-abort label.
pub fn known_aborted(error: &Error) -> bool {
    is_transient(error)
}
