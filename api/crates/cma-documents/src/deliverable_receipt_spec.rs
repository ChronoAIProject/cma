verus! {

pub open spec fn deliverable_task_save_action_result(
    attempt: u8, observed: DeliverableTaskSave, result: DeliverableTaskSaveAction,
) -> bool {
    &&& ((result is Retry) <==> (observed is Conflict && attempt < 3))
    &&& ((result is Exhausted) <==> (observed is Conflict && attempt >= 3))
    &&& ((result is ReadBack) <==> (observed is Saved))
    &&& ((result is NotFound) <==> (observed is NotFound))
    &&& ((result is Unavailable) <==> (observed is Unavailable))
}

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

pub open spec fn deliverable_task_identity_result(
    stored_id: &str, stored_turn: u64, requested_id: &str, answer_turn: u64, result: bool,
) -> bool {
    result <==> (stored_id@, stored_turn) == (requested_id@, answer_turn)
}

pub open spec fn deliverable_task_revision_result(revision: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next as int == revision as int + 1,
        None => revision == u64::MAX,
    }
}

}
