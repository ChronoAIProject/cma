//! Map observed store and provider errors to the image update policy.

use std::future::Future;
use std::time::Duration;

use cma_operation_runner::fenced_timeout::PhaseBError;
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;

use super::image_update_admission::{
    ImagePermitObservation, ImagePermitPreparation, ImageSuspendReplayVerification,
    ImageUpdateFault, ImageUpdateRefusal, image_permit_preparation, image_suspend_replay_confirmed,
    image_suspend_replay_verification, image_update_refusal, nonexecuting_suspend_refusal,
};

// formal: blocked — Represent the refusal and its exact delay in the Runner clock types. | std::time::Duration and Tokio Instant | image_update_refusal | native_image_boot::boot_refusal_preserves_clock_and_custody
pub fn image_update_phase_refusal(
    refusal: ImageUpdateRefusal,
) -> PhaseBError<Duration, tokio::time::Instant> {
    match refusal {
        ImageUpdateRefusal::CustodyLost => PhaseBError::CustodyLost,
        ImageUpdateRefusal::RetryAfterSeconds(seconds) => {
            PhaseBError::RetryAfter(Duration::from_secs(seconds))
        }
        ImageUpdateRefusal::Fatal => PhaseBError::Fatal,
    }
}

// formal: core — Pass the exact Store variant to the proved refusal classifier. | observe_image_update_store_refusal
pub fn image_update_store_error(
    error: SandboxStoreError,
) -> PhaseBError<Duration, tokio::time::Instant> {
    image_update_phase_refusal(observe_image_update_store_refusal(&error))
}

// formal: core — Pass the exact provider variant to the proved refusal classifier. | observe_image_update_provider_refusal
pub fn image_update_provider_error(
    error: &AdapterError,
) -> PhaseBError<Duration, tokio::time::Instant> {
    image_update_phase_refusal(observe_image_update_provider_refusal(error))
}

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

// formal: core — Project the actual provider result and call image_permit_preparation with the retained permit. | image_update_admission::permit_preparation_replays_only_admitted_spec_drift
pub fn observe_image_permit_preparation<T, P>(
    observed: Result<T, AdapterError>,
    prior: Option<P>,
) -> Result<ImagePermitPreparation<T, P>, Box<AdapterError>> {
    let observed = match observed {
        Ok(transition) => ImagePermitObservation::Prepared(transition),
        Err(error @ AdapterError::AdmittedSandboxSpecDrift) => {
            ImagePermitObservation::SpecDrift(error)
        }
        Err(error) => ImagePermitObservation::Refused(error),
    };
    image_permit_preparation(observed, prior).map_err(Box::new)
}

// formal: blocked — Poll the provider on the route proved by image_suspend_replay_verification and pass its actual result to image_suspend_replay_confirmed. | image_update_admission::suspension_replay_requires_a_stored_permit_and_confirmed_stop
pub async fn confirm_image_suspend_replay<P>(
    stored_permit: Option<&P>,
    verify_stopped: impl Future<Output = Result<(), AdapterError>>,
) -> bool {
    let observed = match image_suspend_replay_verification(stored_permit) {
        ImageSuspendReplayVerification::VerifyStopped => Some(verify_stopped.await),
        ImageSuspendReplayVerification::Skip => None,
    };
    image_suspend_replay_confirmed(observed)
}
