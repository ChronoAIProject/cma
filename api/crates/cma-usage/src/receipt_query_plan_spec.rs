verus! {

pub open spec fn receipt_window_query_rule(at_ms: u64, result: Option<ReceiptWindowQuery>) -> bool {
    match result {
        None => at_ms as int > i64::MAX as int,
        Some(plan) => {
            &&& plan.point_ms as int == at_ms as int
            &&& plan.legacy_second as int * 1000 <= at_ms as int
            &&& (at_ms as int) < (plan.legacy_second as int + 1) * 1000
            &&& plan.earliest_start_ms as int + 900_000 == at_ms as int
        }
    }
}

pub open spec fn receipt_revision_matches(requested: Option<u64>, retained: u64) -> bool {
    requested.is_none() || requested == Some(retained)
}

pub open spec fn receipt_history_position_rule(
    history: Seq<u64>, requested: Option<u64>, result: Option<usize>,
) -> bool {
    match result {
        None => forall |i: int| 0 <= i < history.len() ==>
            !receipt_revision_matches(requested, #[trigger] history[i]),
        Some(position) => {
            &&& position < history.len()
            &&& receipt_revision_matches(requested, history[position as int])
            &&& forall |i: int| position < i < history.len() ==>
                !receipt_revision_matches(requested, #[trigger] history[i])
        }
    }
}

}
