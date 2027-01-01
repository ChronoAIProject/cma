//! Resolve the original Home preparation under the Store's single-send decision.

use cma_types::content_digest::order::compare;
use layer3_adapter::{HomePreparation, HomeProvisionReceipt, HomeVolumeReceipt, HomeVolumeStore};

use super::{
    credential_rules::credential_revision,
    home::{
        accepted_home_needs_provider_check, cold_home_progress_timestamp, cold_home_receipt_action,
        ColdHomeReceiptAction, ColdHomeStoreDispatch,
    },
};

// formal: blocked — Carry out the selected Home preparation or check the original accepted receipt. | HomeVolumeStore, HomePreparation and typed HomeVolumeReceipt equality | cold_home_receipt_action, accepted_home_needs_provider_check | home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
pub async fn complete_original_home_dispatch(
    storage: &dyn HomeVolumeStore,
    dispatch: ColdHomeStoreDispatch<Box<HomeProvisionReceipt>>,
    preparation: HomePreparation<'_>,
) -> layer3_adapter::Result<(HomeVolumeReceipt, Option<HomeProvisionReceipt>)> {
    match cold_home_receipt_action(dispatch) {
        ColdHomeReceiptAction::FinishOriginal => preparation.finish().await,
        ColdHomeReceiptAction::ReadObserved => Ok((preparation.observed()?, None)),
        ColdHomeReceiptAction::KeepAccepted(ack) => {
            let home = ack.home();
            let observed = match &preparation {
                HomePreparation::Existing(receipt) => Some(receipt),
                HomePreparation::Create(_) => None,
            };
            if accepted_home_needs_provider_check(
                observed,
                &home.receipt,
                <HomeVolumeReceipt as PartialEq>::eq,
            ) {
                storage.verify(home).await?;
            }
            Ok((home.receipt.clone(), Some(*ack)))
        }
    }
}

// formal: blocked — Advance revision before sampling the clock and keep the later exact timestamp. | wall clock and String ownership | credential_revision, compare, cold_home_progress_timestamp | home_worker::cold_home_revision_keeps_the_later_timestamp
pub fn advance_cold_home_revision(
    revision: &mut u64,
    updated_at: &mut String,
    observe_time: impl FnOnce() -> String,
) -> Option<u64> {
    let previous = *revision;
    *revision = credential_revision(previous)?;
    let now = observe_time();
    if cold_home_progress_timestamp(compare(updated_at.as_bytes(), now.as_bytes())) {
        *updated_at = now;
    }
    Some(previous)
}
