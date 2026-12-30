verus! {

pub open spec fn may_record_delivery_result(
    task_turn: u64,
    reading_turn: u64,
    pending_deliverables: bool,
    status: DeliverableStatus,
    result: bool,
) -> bool {
    result <==> pending_deliverables && task_turn == reading_turn
        && (status is Ready || status is VersionChanged)
}

pub open spec fn deliverable_receipt_matches_result(
    retained_answer: &str,
    retained_delivery: &str,
    requested_answer: &str,
    requested_delivery: &str,
    result: bool,
) -> bool {
    result <==> (retained_answer@, retained_delivery@) == (requested_answer@, requested_delivery@)
}

}
