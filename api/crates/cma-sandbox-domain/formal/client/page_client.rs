use cma_sandbox_domain::store::{
    check_store_page_limit, event_is_after, store_page_selection, SandboxStoreError,
};
use vstd::prelude::*;

verus! {

pub fn check_page_limit(limit: u16) {
    let maximum = check_store_page_limit(200);
    let excessive = check_store_page_limit(201);
    assert(maximum == Ok(200) && excessive == Err(SandboxStoreError::InvalidPage)); // checks store_page_limit_rule with check_page_limit in store_cases::page_selection_and_history_boundaries
    let empty = check_store_page_limit(0);
    assert(empty == Err(SandboxStoreError::InvalidPage));
    let result = check_store_page_limit(limit);
    assert(result is Ok <==> 1 <= limit <= 200);
    assert(result is Ok ==> result->Ok_0 as int == limit as int);
}

pub fn check_page_selection(rows: usize, limit: usize) {
    let lookahead = store_page_selection(3, 2);
    let exact = store_page_selection(2, 2);
    assert(lookahead == (2usize, Some(1usize)) && exact == (2usize, None)); // checks store_page_selection_rule with check_page_selection in store_cases::page_selection_and_history_boundaries
    let empty = store_page_selection(0, 2);
    let zero = store_page_selection(2, 0);
    assert(empty == (0usize, None) && zero == (0usize, None));
    let (len, cursor) = store_page_selection(rows, limit);
    assert(len <= rows && len <= limit);
    assert(cursor is Some <==> 0 < len < rows);
    assert(cursor is Some ==> cursor->0 as int + 1 == len as int);
}

pub fn check_event_after(sequence: u64, after: u64) {
    let seen = event_is_after(7, 7);
    let later = event_is_after(8, 7);
    assert(!seen && later); // checks event_after_rule with check_event_after in store_cases::page_selection_and_history_boundaries
    let earlier = event_is_after(6, 7);
    assert(!earlier);
    let result = event_is_after(sequence, after);
    assert(result <==> sequence > after);
}

}
