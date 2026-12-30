use super::*;
use crate::Caller;
use cma_account::erasure::{
    admit_erasure_request, erasure_owner_session_matches, plan_erasure_request,
    ErasureRequestAdmission, ErasureRequestPlan,
};
use std::sync::Arc;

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
    // formal: core — Use admit_erasure_request before replay and plan_erasure_request before a new receipt is written.
    pub async fn request(
        &self,
        caller: &Caller,
        authority: Option<&OwnerSessionAuthority>,
        key: &str,
        acknowledged: bool,
    ) -> Result<Receipt, AccountDeletionError> {
        match admit_erasure_request(
            authority_matches(caller, authority.map(std::ops::Deref::deref)),
            acknowledged,
            crate::operation::valid_idempotency_key(key.as_bytes()),
        ) {
            ErasureRequestAdmission::Allowed => {}
            ErasureRequestAdmission::RequiresOwnerSession => {
                return Err(AccountDeletionError::RequiresOwnerSession);
            }
            ErasureRequestAdmission::AcknowledgementRequired => {
                return Err(AccountDeletionError::AcknowledgementRequired);
            }
            ErasureRequestAdmission::InvalidIdempotencyKey => {
                return Err(AccountDeletionError::InvalidIdempotencyKey);
            }
        }
        let replay = self
            .store
            .replay(&caller.subject, key)
            .await
            .map_err(public_error)?;
        let deletion = match plan_erasure_request(replay, self.enabled) {
            ErasureRequestPlan::Replay(record) => record,
            ErasureRequestPlan::Unavailable => return Err(AccountDeletionError::Unavailable),
            ErasureRequestPlan::Start => match self
                .store
                .request(&caller.subject, key, &crate::now_rfc3339())
                .await
            {
                Ok(deletion) => deletion,
                Err(ReceiptStoreError::RecoveryRequired) => {
                    self.standing.insert_local(&subject_hash(&caller.subject));
                    return Err(AccountDeletionError::RecoveryRequired);
                }
                Err(error) => return Err(public_error(error)),
            },
        };
        if let Some(hash) = &deletion.active_subject_hash {
            self.standing.insert_local(hash);
        }
        Ok(deletion.receipt())
    }
    // formal: core — Check the subject through authority_matches before awaiting the receipt store.
    pub async fn status(
        &self,
        caller: &Caller,
        authority: Option<&AccountReadAuthority>,
    ) -> Result<Receipt, AccountDeletionError> {
        if !authority_matches(caller, authority) {
            return Err(AccountDeletionError::RequiresOwnerSession);
        }
        self.store
            .latest(&caller.subject)
            .await
            .map_err(public_error)?
            .map(|deletion| deletion.receipt())
            .ok_or(AccountDeletionError::NotFound)
    }
}
fn public_error(error: ReceiptStoreError) -> AccountDeletionError {
    match error {
        ReceiptStoreError::Unavailable => AccountDeletionError::Unavailable,
        ReceiptStoreError::AcknowledgementRequired => AccountDeletionError::AcknowledgementRequired,
        ReceiptStoreError::RequiresOwnerSession => AccountDeletionError::RequiresOwnerSession,
        ReceiptStoreError::NotFound => AccountDeletionError::NotFound,
        ReceiptStoreError::Conflict => AccountDeletionError::Conflict,
        ReceiptStoreError::Invalid => AccountDeletionError::Invalid,
        ReceiptStoreError::InvalidIdempotencyKey => AccountDeletionError::InvalidIdempotencyKey,
        ReceiptStoreError::StaleFence => AccountDeletionError::StaleFence,
        ReceiptStoreError::RecoveryRequired => AccountDeletionError::RecoveryRequired,
        ReceiptStoreError::InProgress => AccountDeletionError::InProgress,
        ReceiptStoreError::Store(detail) => AccountDeletionError::Store(detail),
    }
}

// formal: core — Project the authenticated subjects into erasure_owner_session_matches.
fn authority_matches(caller: &Caller, authority: Option<&AccountReadAuthority>) -> bool {
    erasure_owner_session_matches(
        caller.subject.as_str(),
        authority.map(|authority| authority.subject().as_str()),
    )
}
