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
    use super::super::home::{proof_unavailable, require_current};
    let mismatch = || HomeReleaseFailure::Permanent(AttemptError::AuthorityMismatch);
    require_current(current)?;
    let (original, delete) = store
        .dispatched_home_receipts(debt, target)
        .await
        .map_err(|_| HomeReleaseFailure::Retry(AttemptError::Unavailable))?
        .ok_or_else(proof_unavailable)?;
    if !original.matches_original(&target.request, &target.operation_id)
        || target.request.sandbox_id != debt.sandbox_id
        || !storage.accepts_scope(original.provider_scope())
    {
        return Err(mismatch());
    }
    require_current(current)?;
    let needs_checkpoint = delete.is_none();
    let delete = match delete {
        Some(delete) => delete,
        None => storage
            .delete_original_home(&original, &debt.debt_key)
            .await
            .map_err(|_| proof_unavailable())?,
    };
    if delete.validate().is_err()
        || delete.original() != &original
        || delete.operation_id() != debt.debt_key
    {
        return Err(mismatch());
    }
    if needs_checkpoint
        && !store
            .retain_home_delete_ack(debt, target, &delete)
            .await
            .map_err(|_| HomeReleaseFailure::Retry(AttemptError::Unavailable))?
    {
        return Err(proof_unavailable());
    }
    require_current(current)?;
    let proof = storage
        .observe_home_finality(&delete)
        .await
        .map_err(|_| proof_unavailable())?;
    if proof.validate().is_err() || proof.delete_receipt() != delete {
        return Err(mismatch());
    }
    require_current(current)?;
    Ok(proof)
}
