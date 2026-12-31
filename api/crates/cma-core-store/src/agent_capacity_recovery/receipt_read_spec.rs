use super::result_rules::recovery_identity_result;

verus! {

pub open spec fn recovery_receipt_step_rule(revision: u64, step: Option<u64>) -> bool {
    match step {
        None => revision == 1,
        Some(number) => revision != 1 && number == revision,
    }
}

pub open spec fn recovery_receipt_event_rule(phase: ResultPhase, through: u64, point: Option<u64>) -> bool {
    match point {
        None => !(phase is Completed),
        Some(sequence) => phase is Completed && sequence == through,
    }
}

pub open spec fn recovery_receipt_request_rule(stored: ReceiptRequest, request: ReceiptRequest, allowed: bool) -> bool {
    let same_request = (stored.failure_sequence, stored.requested_at@) == (request.failure_sequence, request.requested_at@);
    allowed == (recovery_identity_result(stored.identity, request.identity, true) && same_request)
}

pub open spec fn recovery_publication_observation_rule<T, E>(
    observed: Result<Option<T>, E>, result: Result<T, ReceiptReadFailure<E>>,
) -> bool {
    match result {
        Ok(row) => observed == Ok(Some(row)),
        Err(ReceiptReadFailure::Unresolved) => observed == Ok(None),
        Err(ReceiptReadFailure::Driver(error)) => observed == Err(error),
    }
}

}
