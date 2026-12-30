verus! {

pub open spec fn launch_reconciliation_result<T, E, D>(
    readback: Result<Result<T, E>, D>,
    ambiguous: D,
    result: Result<T, LaunchReconciliationError<E, D>>,
) -> bool {
    &&& readback is Err ==> result == Err(LaunchReconciliationError::Wait { reason: readback->Err_0, ambiguous })
    &&& readback is Ok && readback->Ok_0 is Err ==> result == Err(LaunchReconciliationError::Readback(readback->Ok_0->Err_0))
    &&& readback is Ok && readback->Ok_0 is Ok ==> result == Ok(readback->Ok_0->Ok_0)
}
}
