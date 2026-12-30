use cma_kit_mongo::index_build::{classify_reply, timeout_millis};

verus! {

pub fn check_index_build_timeout(seconds: u64) {
    let general = timeout_millis(seconds);
    if seconds <= 2_147_483 {
        assert(general is Ok && (general->Ok_0) as int == seconds as int * 1_000);
    }
    let limit = timeout_millis(2_147_483);
    let over = timeout_millis(2_147_484);
    assert(limit == Ok(2_147_483_000) && over == Err("Query index timeout is too large")); // checks index_build_timeout_rule as index-build-timeout with check_index_build_timeout in index_build::index_build_preserves_command_shape_and_timeout_limits
}

pub fn check_index_build_reply(concern_error: bool, before: Option<i64>, after: Option<i64>) {
    let general = classify_reply(concern_error, before, after);
    assert(general is Ok ==> !concern_error && before is Some && after is Some);
    let unacknowledged = classify_reply(true, None, Some(0));
    let malformed = classify_reply(false, Some(3), None);
    let existing = classify_reply(false, Some(3), Some(3));
    let created = classify_reply(false, Some(3), Some(4));
    let inconsistent = classify_reply(false, Some(3), Some(5));
    assert(unacknowledged == Err("Query index acknowledgement uncertain; inspect and resume") && malformed == Err("index metadata number malformed") && existing == Ok(false) && created == Ok(true) && inconsistent == Err("Query index result count inconsistent")); // checks index_build_reply_rule as index-build-reply with check_index_build_reply in index_build::index_build_reply_requires_acknowledgment_and_exact_counts
}

} // verus!
