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

}
