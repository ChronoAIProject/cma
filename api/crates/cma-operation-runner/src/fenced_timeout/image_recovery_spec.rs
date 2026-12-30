verus! {

pub open spec fn image_recovery_result<Evidence, Delay, Wake>(
    observed: &Result<Option<Evidence>, PhaseBError<Delay, Wake>>,
    result: &Result<Option<Evidence>, ImageRecoveryFailure>,
) -> bool {
    let retry_or_custody_loss = (*observed matches Err(PhaseBError::CustodyLost))
        || (*observed matches Err(PhaseBError::RetryAfter(_)))
        || (*observed matches Err(PhaseBError::RetryNativeHomeAt { .. }));
    &&& (*result == Ok(None) <==> *observed == Ok(None) || retry_or_custody_loss)
    &&& (*result == Err(ImageRecoveryFailure::RetainedRuntimeUnverified)
        <==> *observed matches Err(PhaseBError::RetainedRuntimeUnverified))
    &&& (*result == Err(ImageRecoveryFailure::ProviderFinalityMissing)
        <==> (*observed matches Err(PhaseBError::Fatal))
            || (*observed matches Err(PhaseBError::CreateCredentialExpiry)))
    &&& ((*result matches Ok(Some(_))) <==> (*observed matches Ok(Some(_))))
    &&& (*result matches Ok(Some(evidence)) ==> *observed == Ok(Some(evidence)))
}

}
