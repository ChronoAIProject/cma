use cma_operation_runner::fenced_timeout::{
    image_recovery::{classify_image_recovery, ImageRecoveryFailure},
    PhaseBError,
};
use vstd::prelude::*;

verus! {

pub fn check_image_recovery(outcome: Result<Option<(u64, u64)>, PhaseBError<u32, u64>>) {
    let ghost original = outcome;
    let result = classify_image_recovery(outcome);
    assert(original matches Ok(Some(evidence)) ==> result == Ok(Some(evidence))); // checks image_recovery_result with image_recovery_client::check_image_recovery in fenced_timeout::image_recovery::image_rollback_keeps_evidence_and_distinguishes_failures
    assert(result == Err(ImageRecoveryFailure::RetainedRuntimeUnverified)
        <==> original matches Err(PhaseBError::RetainedRuntimeUnverified));
    assert(result == Err(ImageRecoveryFailure::ProviderFinalityMissing)
        <==> (original matches Err(PhaseBError::Fatal))
            || (original matches Err(PhaseBError::CreateCredentialExpiry)));

    let present = classify_image_recovery::<_, u32, u64>(Ok(Some((19_u64, 43_u64))));
    assert(present == Ok(Some((19, 43))));
    let waiting = classify_image_recovery::<u64, u32, _>(Err(PhaseBError::RetryNativeHomeAt {
        ready_at: 29_u64,
        class: None,
    }));
    assert(waiting == Ok(None));
    let unverified = classify_image_recovery::<u64, u32, u64>(Err(PhaseBError::RetainedRuntimeUnverified));
    assert(unverified == Err(ImageRecoveryFailure::RetainedRuntimeUnverified));
}

}
