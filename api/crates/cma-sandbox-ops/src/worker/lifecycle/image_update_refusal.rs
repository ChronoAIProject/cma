//! Map observed store and provider errors to the image update policy.

use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;

use super::image_update_admission::{
    image_update_refusal, nonexecuting_suspend_refusal, ImageUpdateFault, ImageUpdateRefusal,
};

// formal: core — Project the exact store variant for image_update_refusal. | image_update_admission::image_update_refusal_preserves_custody_and_retry_delay
pub fn observe_image_update_store_refusal(error: &SandboxStoreError) -> ImageUpdateRefusal {
    image_update_refusal(match error {
        SandboxStoreError::Conflict | SandboxStoreError::NotFound => ImageUpdateFault::LostCustody,
        SandboxStoreError::Unavailable(_) => ImageUpdateFault::Unavailable,
        _ => ImageUpdateFault::Other,
    })
}

// formal: core — Project the exact provider variant for image_update_refusal. | image_update_admission::image_update_refusal_preserves_custody_and_retry_delay
pub fn observe_image_update_provider_refusal(error: &AdapterError) -> ImageUpdateRefusal {
    image_update_refusal(match error {
        AdapterError::StaleFence { .. } => ImageUpdateFault::LostCustody,
        AdapterError::Unavailable(_) => ImageUpdateFault::Unavailable,
        _ => ImageUpdateFault::Other,
    })
}

// formal: core — Project the provider stale-fence variant into nonexecuting_suspend_refusal. | image_update_admission::nonexecuting_suspend_retries_except_on_a_stale_fence
pub fn observe_nonexecuting_suspend_refusal(error: &AdapterError) -> ImageUpdateRefusal {
    nonexecuting_suspend_refusal(matches!(error, AdapterError::StaleFence { .. }))
}
