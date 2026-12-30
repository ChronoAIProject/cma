use cma_kit_mongo::index_abort::{
    require_absent, require_acknowledged, require_predecessor, require_visible, PreviousAttempt,
};

verus! {

pub fn check_index_abort_predecessor(
    completed: Option<bool>, previous: Option<PreviousAttempt<'_>>, image: &str, fence: i64,
) {
    let general = require_predecessor(completed, previous, image, fence);
    assert(general is Ok ==> completed == Some(false) && previous is Some);
    proof {
        reveal_strlit("fixed");
        reveal_strlit("other");
        reveal_strlit("running");
        reveal_strlit("failed");
    }
    let running = PreviousAttempt { image: Some("fixed"), fence: Some(11), outcome: Some("running") };
    let admitted = require_predecessor(Some(false), Some(running), "fixed", 11);
    let wrong_image = require_predecessor(Some(false), Some(running), "other", 11);
    let stale = require_predecessor(Some(false), Some(running), "fixed", 12);
    let missing = require_predecessor(Some(false), None, "fixed", 11);
    let completed = require_predecessor(Some(true), None, "fixed", 11);
    assert(admitted == Ok(()) && wrong_image == Err("abort attempt identity does not match") && stale == wrong_image && missing == Err("abort requires an existing build attempt") && completed == Err("completed manifest requires reviewed forward recovery")); // checks index_abort_predecessor_rule as index-abort-predecessor with check_index_abort_predecessor in index_abort::index_abort_requires_an_incomplete_manifest_and_exact_first_attempt
}

pub fn check_index_abort_visible(pending: Result<usize, &'static str>) {
    let general = require_visible(pending);
    assert(general is Ok ==> pending is Ok);
    let exact = require_visible(Ok(0));
    let missing = require_visible(Ok(1));
    let failed = require_visible(Err("fixture inventory refusal"));
    assert(exact == Ok(()) && missing == Err("abort target is not visible; reconcile server build state") && failed == Err("fixture inventory refusal")); // checks index_abort_visible_rule as index-abort-visible with check_index_abort_visible in index_abort::index_abort_requires_target_visibility_then_acknowledged_absence
}

pub fn check_index_abort_acknowledged(concern_error: bool) {
    let general = require_acknowledged(concern_error);
    assert(general is Ok ==> !concern_error);
    let success = require_acknowledged(false);
    let uncertain = require_acknowledged(true);
    assert(success == Ok(()) && uncertain == Err("index drop acknowledgement uncertain; destructive barrier retained for reviewed forward recovery")); // checks index_abort_acknowledged_rule as index-abort-ack with check_index_abort_acknowledged in index_abort::index_abort_requires_target_visibility_then_acknowledged_absence
}

pub fn check_index_abort_absent(pending: usize) {
    let general = require_absent(pending);
    assert(general is Ok ==> pending == 1);
    let visible = require_absent(0);
    let missing = require_absent(1);
    let invalid = require_absent(2);
    assert(missing == Ok(()) && visible == Err("index remains after drop; destructive barrier retained for server reconciliation") && invalid == visible); // checks index_abort_absent_rule as index-abort-absent with check_index_abort_absent in index_abort::index_abort_requires_target_visibility_then_acknowledged_absence
}

} // verus!
