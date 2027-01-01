verus! {

pub open spec fn recovery_unavailable(error: &crate::AdapterError) -> bool {
    error is RuntimeStartupHold || error is Unavailable || error is RuntimeCapacity
        || error is TransactionCleanupCapacityExhausted || error is AtCapacity
}

pub open spec fn recovery_refusal_category_rule(error: &crate::AdapterError, refusal: Reason, result: Reason) -> bool {
    &&& recovery_unavailable(error) ==> result == Reason::Unavailable
    &&& !recovery_unavailable(error) ==> result == refusal
}

pub open spec fn recovery_result_reason_rule<T>(result: &crate::Result<T>, refusal: Reason, reason: Reason) -> bool {
    match result {
        Ok(_) => reason == Reason::Success,
        Err(error) => recovery_refusal_category_rule(error, refusal, reason),
    }
}

pub open spec fn recovery_proof_correlation_rule(stage: Stage) -> bool {
    stage is Proof
}

pub open spec fn recovery_admitted_rule(stage: Stage, reason: Reason) -> bool {
    stage is Admission && reason is Success
}

}
