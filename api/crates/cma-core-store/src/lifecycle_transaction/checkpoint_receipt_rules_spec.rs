verus! {

pub open spec fn begins_checkpoint_capture_rule(
    capturing: bool, next_captures: bool, begins: bool,
) -> bool {
    !begins == (capturing || !next_captures)
}

pub open spec fn written_capture_fence_rule(stored: Option<i64>, fence: Option<i64>) -> bool {
    &&& fence is Some == (stored matches Some(value) && value > 0)
    &&& fence is Some ==> fence == stored
}

pub open spec fn receipt_database_matches_rule(recorded: &str, current: &str, same: bool) -> bool {
    same == (recorded@ == current@)
}

pub open spec fn captured_child_confirmed_rule(
    same_content: bool, stored: Option<i64>, recorded: i64, confirmed: bool,
) -> bool {
    confirmed == (same_content && stored == Some(recorded))
}

} // verus!
