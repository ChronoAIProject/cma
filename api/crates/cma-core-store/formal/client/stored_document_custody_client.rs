use cma_core_store::create_rollback::stored_document_custody::*;
use vstd::prelude::*;

verus! {

pub fn check_stored_document_match(expected: &u32, exact: &u32, foreign: &u32)
    requires *expected == *exact, *expected != *foreign,
{
    let matching = stored_document_matches(expected, Some(exact), |left: &u32, right: &u32| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    let wrong = stored_document_matches(expected, Some(foreign), |left: &u32, right: &u32| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    let absent = stored_document_matches(expected, None, |left: &u32, right: &u32| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    assert(matching && !wrong && !absent); // checks stored_document_match_result with stored_document_custody_client::check_stored_document_match in stored_document_custody::stored_document_match_preserves_raw_equality_and_absence
}

proof fn stored_document_matches_has_one_answer<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    expected: &'a D, retained: Option<&'a D>, same: Same, first: bool, second: bool,
)
    requires stored_document_match_answers(expected, retained, same),
        stored_document_match_result(expected, retained, same, first),
        stored_document_match_result(expected, retained, same, second),
    ensures first == second,
{
}

}
