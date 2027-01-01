verus! {

pub open spec fn observation_batch_rule<Record, StoreError, Deadline>(
    expected: usize,
    observed: &Result<Result<Vec<Record>, StoreError>, Deadline>,
    result: &Result<Vec<Record>, ObservationBatchFailure>,
) -> bool {
    match result {
        Ok(selected) =>
            observed matches Ok(Ok(records)) && records@.len() == expected
                && selected@ == records@,
        Err(ObservationBatchFailure::Incomplete) =>
            observed matches Ok(Ok(records)) && records@.len() != expected,
        Err(ObservationBatchFailure::StoreError) => observed matches Ok(Err(_)),
        Err(ObservationBatchFailure::Deadline) => observed is Err,
    }
}

}
