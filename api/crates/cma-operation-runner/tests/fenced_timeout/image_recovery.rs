use cma_operation_runner::fenced_timeout::{
    image_recovery::{classify_image_recovery, ImageRecoveryFailure},
    PhaseBError,
};

#[test]
fn image_rollback_keeps_evidence_and_distinguishes_failures() {
    use ImageRecoveryFailure::{ProviderFinalityMissing, RetainedRuntimeUnverified};

    for (observed, expected) in [
        (Ok(Some((19, 43))), Ok(Some((19, 43)))),
        (Ok(None), Ok(None)),
        (Err(PhaseBError::CustodyLost), Ok(None)),
        (Err(PhaseBError::RetryAfter(12_u32)), Ok(None)),
        (
            Err(PhaseBError::RetryNativeHomeAt {
                ready_at: 29_u64,
                class: Some("retry"),
            }),
            Ok(None),
        ),
        (Err(PhaseBError::Fatal), Err(ProviderFinalityMissing)),
        (Err(PhaseBError::CreateCredentialExpiry), Err(ProviderFinalityMissing)),
        (Err(PhaseBError::RetainedRuntimeUnverified), Err(RetainedRuntimeUnverified)),
    ] {
        assert_eq!(classify_image_recovery(observed), expected);
    }
}
