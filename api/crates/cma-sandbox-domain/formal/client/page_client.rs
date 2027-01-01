use cma_sandbox_domain::store::{
    check_store_page_limit, event_is_after, store_key_after_cursor, store_page_selection, SandboxStoreError,
};
use vstd::prelude::*;

verus! {

pub fn check_page_limit(limit: u16) {
    let maximum = check_store_page_limit(200);
    let excessive = check_store_page_limit(201);
    assert(maximum == Ok(200) && excessive == Err(SandboxStoreError::InvalidPage)); // checks store_page_limit_rule with page_client::check_page_limit in store_cases::page_selection_and_history_boundaries
    let empty = check_store_page_limit(0);
    assert(empty == Err(SandboxStoreError::InvalidPage));
    let result = check_store_page_limit(limit);
    assert(result is Ok <==> 1 <= limit <= 200);
    assert(result is Ok ==> result->Ok_0 as int == limit as int);
}

pub fn check_page_selection(rows: usize, limit: usize) {
    let lookahead = store_page_selection(3, 2);
    let exact = store_page_selection(2, 2);
    assert(lookahead == (2usize, Some(1usize)) && exact == (2usize, None)); // checks store_page_selection_rule with page_client::check_page_selection in store_cases::page_selection_and_history_boundaries
    let empty = store_page_selection(0, 2);
    let zero = store_page_selection(2, 0);
    assert(empty == (0usize, None) && zero == (0usize, None));
    let (len, cursor) = store_page_selection(rows, limit);
    assert(len <= rows && len <= limit);
    assert(cursor is Some <==> 0 < len < rows);
    assert(cursor is Some ==> cursor->0 as int + 1 == len as int);
}

pub fn check_cursor_key(key: &[u8], cursor: Option<&[u8]>) {
    let first: &[u8] = &[b'a'; 1];
    let longer: &[u8] = &[b'a'; 2];
    assert(first@ =~= seq![b'a']);
    assert(longer@ =~= seq![b'a', b'a']);
    let prefix = store_key_after_cursor(longer, Some(first));
    let equal = store_key_after_cursor(first, Some(first));
    assert(prefix && !equal); // checks store_page_after_rule with page_client::check_cursor_key in store_cases::page_selection_and_history_boundaries
    let initial = store_key_after_cursor(first, None);
    let earlier = store_key_after_cursor(first, Some(longer));
    assert(initial && !earlier);
    let result = store_key_after_cursor(key, cursor);
    assert(cursor is None ==> result);
    assert(cursor is Some && cursor->0@ == key@ ==> !result);
    assert(cursor is Some && result && key@.len() <= cursor->0@.len() ==> exists|i: int|
        0 <= i < key@.len() && #[trigger] cursor->0@[i] < key@[i]);
}

pub fn check_event_after(sequence: u64, after: u64) {
    let seen = event_is_after(7, 7);
    let later = event_is_after(8, 7);
    assert(!seen && later); // checks event_after_rule with page_client::check_event_after in store_cases::page_selection_and_history_boundaries
    let earlier = event_is_after(6, 7);
    assert(!earlier);
    let result = event_is_after(sequence, after);
    assert(result <==> sequence > after);
}

}
