//! Advance or release the original provider-backed Home.

use layer2_core::{sandbox::SandboxHome, SandboxId};
use layer3_adapter::{AdapterError, HomeVolumePolicy, SandboxAdapter};

use crate::native_home_progress;
use crate::native_home_progress_rules::{
    home_progress_admission, home_progress_effect, home_release_effect, HomeProgressEffect,
    HomeProgressRefusal, HomeReleaseEffect,
};
use crate::worker::home::{cold_home_reservation, ColdHomeReservation};

// formal: blocked — Validate the original Home, resolve its volume store and run the selected storage or native effect. | SandboxHome, SandboxAdapter and HomeVolumeStore | cold_home_reservation, home_progress_admission and home_progress_effect | native_claim_cadence::home_progress_preserves_store_resolution_order
pub async fn next_home(
    adapter: &dyn SandboxAdapter,
    id: &SandboxId,
    current: Option<&SandboxHome>,
    policy: Option<&HomeVolumePolicy>,
) -> Result<Option<SandboxHome>, AdapterError> {
    let home = match cold_home_reservation(current) {
        ColdHomeReservation::Keep(home) => home,
        ColdHomeReservation::Read => {
            return policy
                .map(|policy| {
                    SandboxHome::reserve(id, policy.clone())
                        .map_err(|error| AdapterError::Rejected(error.to_string()))
                })
                .transpose();
        }
    };
    home.validate(id)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    home_progress_admission(
        home.released,
        home.native_pool
            .as_ref()
            .map(|native| (native.cleaned, native.cleanup.is_some())),
    )
    .map_err(|refusal| {
        AdapterError::Rejected(
            match refusal {
                HomeProgressRefusal::Released => "released home cannot be provisioned again",
                HomeProgressRefusal::NativeRetiring => "native home is already retiring",
            }
            .into(),
        )
    })?;
    let store = adapter.home_volumes().ok_or_else(|| {
        AdapterError::Unsupported("durable home storage is not configured".into())
    })?;
    match home_progress_effect(home.attachment(), home.native_pool.is_some()) {
        HomeProgressEffect::Verify(attachment) => {
            store.verify(&attachment).await?;
            Ok(None)
        }
        HomeProgressEffect::AdvanceNative => native_home_progress::next(adapter, home).await,
        HomeProgressEffect::Prepare => {
            let receipt = store.prepare(&home.request).await?;
            let mut next = home.clone();
            next.bind(receipt)
                .map_err(|error| AdapterError::Rejected(error.to_string()))?;
            Ok(Some(next))
        }
    }
}

// formal: blocked — Resolve the original store, remove its captures and recorded storage, and mark release only after success. | SandboxAdapter and HomeVolumeStore | home_release_effect | native_claim_cadence::home_release_waits_for_cleanup_and_removes_captures_first
pub async fn release_home(
    adapter: &dyn SandboxAdapter,
    home: &mut SandboxHome,
) -> Result<(), AdapterError> {
    match home_release_effect(
        home.released,
        home.native_pool.as_ref().map(|native| native.cleaned),
    ) {
        HomeReleaseEffect::Complete => return Ok(()),
        HomeReleaseEffect::CleanupPending => {
            return Err(AdapterError::Rejected(
                "native claim and Pod cleanup must finish before home release".into(),
            ))
        }
        HomeReleaseEffect::Remove => {}
    }
    let store = adapter.home_volumes().ok_or_else(|| {
        AdapterError::Unsupported("durable home storage is not configured".into())
    })?;
    if let Some(attachment) = home.attachment() {
        store.remove_captures(&attachment).await?;
    }
    store.remove(&home.request, home.receipt.as_ref()).await?;
    home.released = true;
    Ok(())
}
