//! Release only the sole acknowledged Home POST, under the original retirement debt.
use super::*;
use crate::store::outbox_debts::DebtPayload;
use cma_sandbox_ops::outbox_home_rules::{
    home_delete_ack, home_delete_finality, home_dispatch_authority,
};
use layer3_adapter::HomeVolumeStore;

pub(super) async fn release(
    store: &OutboxDebtStore,
    debt: &DebtCandidate,
    target: &HomeReleaseTarget,
    storage: &dyn HomeVolumeStore,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<layer3_adapter::HomeFinalityReceipt, HomeReleaseFailure> {
    use super::super::home::{proof_unavailable, require_current};
    let mismatch = || HomeReleaseFailure::Permanent(AttemptError::AuthorityMismatch);
    require_current(current)?;
    let failed;
    let target = match target {
        HomeReleaseTarget::Dispatched(target) => target.as_ref(),
        HomeReleaseTarget::Confirmed(home) if matches!(debt.payload, DebtPayload::Home(_)) => {
            failed = store
                .failed_create_home_dispatch(debt, home)
                .await
                .map_err(|_| HomeReleaseFailure::Retry(AttemptError::Unavailable))?
                .ok_or_else(proof_unavailable)?;
            &failed
        }
        _ => return Err(proof_unavailable()),
    };
    let (original, delete) = store
        .dispatched_home_receipts(debt, target)
        .await
        .map_err(|_| HomeReleaseFailure::Retry(AttemptError::Unavailable))?
        .ok_or_else(proof_unavailable)?;
    let exact_original = original.matches_original(&target.request, &target.operation_id);
    let exact_sandbox = target.request.sandbox_id == debt.sandbox_id;
    let scope_accepted =
        exact_original && exact_sandbox && storage.accepts_scope(original.provider_scope());
    if !home_dispatch_authority(exact_original, exact_sandbox, scope_accepted) {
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
    if !home_delete_ack(
        delete.validate().is_ok(),
        delete.original() == &original,
        delete.operation_id() == debt.debt_key,
    ) {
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
    if !home_delete_finality(proof.validate().is_ok(), proof.delete_receipt() == delete) {
        return Err(mismatch());
    }
    require_current(current)?;
    Ok(proof)
}
