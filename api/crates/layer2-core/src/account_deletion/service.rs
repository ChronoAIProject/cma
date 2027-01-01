use super::*;
use crate::{Caller, SubjectId};
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};

#[async_trait]
pub trait AccountDeletionStore: Send + Sync {
    async fn replay(
        &self,
        subject: &SubjectId,
        key: &str,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn request(
        &self,
        subject: &SubjectId,
        key: &str,
        at: &str,
    ) -> Result<AccountDeletion, AccountDeletionError>;
    async fn active(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn latest(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    async fn get(
        &self,
        id: &AccountDeletionId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    /// Recheck timed holds before the worker samples its ordinary claim clock.
    // formal: no decision — The default supplies no timed recheck.
    async fn recheck_blocked(&self, _now: &str) -> Result<(), AccountDeletionError> {
        Ok(())
    }
    async fn claim_due(
        &self,
        holder: &str,
        now: &str,
        lease: Duration,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError>;
    /// Write the receipt, events and supplied effect progress atomically.
    async fn commit(
        &self,
        deletion: AccountDeletion,
        events: Vec<ErasureEvent>,
        expected_revision: u64,
        expected_lease_token: Option<&str>,
        checkpoint: Option<ErasureCheckpoint>,
    ) -> Result<(), AccountDeletionError>;
    /// After an uncertain commit: whether exactly this transition is the
    /// durable state, including its effect progress. A competing transition
    /// from the same revision is never mistaken for it.
    async fn committed(
        &self,
        intended: &AccountDeletion,
        checkpoint: Option<&ErasureCheckpoint>,
    ) -> Result<bool, AccountDeletionError>;
}
#[async_trait]
pub trait AccountErasureEffects: Send + Sync {
    async fn run(
        &self,
        deletion: &AccountDeletion,
        step: ErasureStep,
    ) -> Result<StepOutcome, ErasureFailure>;
    /// Called once by the replica whose commit completed the erasure, after
    /// that commit. Not called again if the process stops first.
    async fn completed(&self, _deletion: &AccountDeletion) {}
}
pub struct AccountDeletionService {
    store: Arc<dyn AccountDeletionStore>,
    standing: Arc<dyn AccountStanding>,
    enabled: bool,
}
impl AccountDeletionService {
    pub fn new(
        store: Arc<dyn AccountDeletionStore>,
        standing: Arc<dyn AccountStanding>,
        enabled: bool,
    ) -> Self {
        Self {
            store,
            standing,
            enabled,
        }
    }
    pub async fn request(
        &self,
        caller: &Caller,
        authority: Option<&OwnerSessionAuthority>,
        key: &str,
        acknowledged: bool,
    ) -> Result<Receipt, AccountDeletionError> {
        require_reader(caller, authority.map(std::ops::Deref::deref))?;
        if !acknowledged {
            return Err(AccountDeletionError::AcknowledgementRequired);
        }
        if !crate::operation::valid_idempotency_key(key.as_bytes()) {
            return Err(AccountDeletionError::InvalidIdempotencyKey);
        }
        let deletion = if let Some(record) = self.store.replay(&caller.subject, key).await? {
            record
        } else {
            if !self.enabled {
                return Err(AccountDeletionError::Unavailable);
            }
            match self
                .store
                .request(&caller.subject, key, &crate::now_rfc3339())
                .await
            {
                Ok(deletion) => deletion,
                Err(AccountDeletionError::RecoveryRequired) => {
                    self.standing.insert_local(&subject_hash(&caller.subject));
                    return Err(AccountDeletionError::RecoveryRequired);
                }
                Err(error) => return Err(error),
            }
        };
        if let Some(hash) = &deletion.active_subject_hash {
            self.standing.insert_local(hash);
        }
        Ok(deletion.receipt())
    }
    pub async fn status(
        &self,
        caller: &Caller,
        authority: Option<&AccountReadAuthority>,
    ) -> Result<Receipt, AccountDeletionError> {
        require_reader(caller, authority)?;
        self.store
            .latest(&caller.subject)
            .await?
            .map(|deletion| deletion.receipt())
            .ok_or(AccountDeletionError::NotFound)
    }
}
// Only the request method requires an owner session. Both operations bind the subject.
fn require_reader(
    caller: &Caller,
    authority: Option<&AccountReadAuthority>,
) -> Result<(), AccountDeletionError> {
    if authority.is_some_and(|authority| authority.subject() == &caller.subject) {
        Ok(())
    } else {
        Err(AccountDeletionError::RequiresOwnerSession)
    }
}
