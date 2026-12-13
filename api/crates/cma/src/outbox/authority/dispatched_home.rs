//! Release only the sole acknowledged Home POST, under the original retirement debt.
use super::*;
use crate::store::outbox_debts::DispatchedHome;
use layer3_adapter::HomeVolumeStore;

pub(super) async fn release(
    store: &OutboxDebtStore,
    debt: &DebtCandidate,
    target: &DispatchedHome,
    storage: &dyn HomeVolumeStore,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<layer3_adapter::HomeFinalityReceipt, HomeReleaseFailure> {
    let check = || {
        if current() {
            Ok(())
        } else {
            Err(HomeReleaseFailure::CustodyLost)
        }
    };
    let pending = || HomeReleaseFailure::Retry(AttemptError::ProofUnavailable);
    let mismatch = || HomeReleaseFailure::Permanent(AttemptError::AuthorityMismatch);
    check()?;
    let (original, delete) = store
        .dispatched_home_receipts(debt, target)
        .await
        .map_err(|_| HomeReleaseFailure::Retry(AttemptError::Unavailable))?
        .ok_or_else(pending)?;
    if original.validate().is_err()
        || original.operation_id() != target.operation_id
        || original.home().request != target.request
        || original.home().receipt.native_authority.is_some()
        || target.request.sandbox_id != debt.sandbox_id
        || target.request.scope.as_ref() != Some(original.provider_scope())
        || !storage.accepts_scope(original.provider_scope())
    {
        return Err(mismatch());
    }
    check()?;
    let delete = match delete {
        Some(delete) => delete,
        None => {
            let delete = storage
                .delete_original_home(&original, &debt.debt_key)
                .await
                .map_err(|_| pending())?;
            if delete.validate().is_err()
                || delete.original() != &original
                || delete.operation_id() != debt.debt_key
            {
                return Err(mismatch());
            }
            if !store
                .retain_home_delete_ack(debt, target, &delete)
                .await
                .map_err(|_| HomeReleaseFailure::Retry(AttemptError::Unavailable))?
            {
                return Err(pending());
            }
            delete
        }
    };
    if delete.validate().is_err()
        || delete.original() != &original
        || delete.operation_id() != debt.debt_key
    {
        return Err(mismatch());
    }
    check()?;
    let proof = storage
        .observe_home_finality(&delete)
        .await
        .map_err(|_| pending())?;
    if proof.validate().is_err() || proof.delete_receipt() != delete {
        return Err(mismatch());
    }
    check()?;
    Ok(proof)
}
