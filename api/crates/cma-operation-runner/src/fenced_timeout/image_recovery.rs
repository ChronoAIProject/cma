//! Classify the result of the retained image rollback effect.

use super::PhaseBError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_recovery_spec.rs");

/// Why the retained image rollback could not supply evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ImageRecoveryFailure {
    RetainedRuntimeUnverified,
    ProviderFinalityMissing,
}

/// Rule — Preserve successful rollback evidence. Custody loss and retries supply no evidence. Distinguish unverified runtime from missing provider finality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_recovery_result(&observed, &result)))]
pub fn classify_image_recovery<Evidence, Delay, Wake>(
    observed: Result<Option<Evidence>, PhaseBError<Delay, Wake>>,
) -> Result<Option<Evidence>, ImageRecoveryFailure> {
    match observed {
        Ok(evidence) => Ok(evidence),
        Err(
            PhaseBError::CustodyLost
            | PhaseBError::RetryAfter(_)
            | PhaseBError::RetryNativeHomeAt { .. },
        ) => Ok(None),
        Err(PhaseBError::RetainedRuntimeUnverified) => {
            Err(ImageRecoveryFailure::RetainedRuntimeUnverified)
        }
        Err(PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry) => {
            Err(ImageRecoveryFailure::ProviderFinalityMissing)
        }
    }
}
