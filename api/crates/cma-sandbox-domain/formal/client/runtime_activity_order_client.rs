use cma_sandbox_domain::store::runtime_activity::{
    activity_ids_ordered, activity_row_available, activity_row_count_allowed, capture_log_count_matches,
};
use vstd::prelude::*;

verus! {

pub fn check_capture_log_count(rows: usize, published: usize) {
    let complete = capture_log_count_matches(4_096, 4_096);
    let oversized = capture_log_count_matches(4_097, 4_097);
    let gap = capture_log_count_matches(4_095, 4_096);
    assert(complete && !oversized && !gap); // checks capture_log_count_rule with runtime_activity_order_client::check_capture_log_count in store_cases::activity_collections_limit_rows_and_require_strict_byte_order
    let result = capture_log_count_matches(rows, published);
    assert(result <==> rows == published && rows < 4_097);
}

pub fn check_row_available(rows: usize) {
    let last = activity_row_available(511);
    let full = activity_row_available(512);
    assert(last && !full); // checks activity_row_available_rule with runtime_activity_order_client::check_row_available in store_cases::activity_collections_limit_rows_and_require_strict_byte_order
    let result = activity_row_available(rows);
    assert(result <==> rows < 512);
}

pub fn check_activity_count(rows: usize) {
    let full = activity_row_count_allowed(512);
    let excess = activity_row_count_allowed(513);
    assert(full && !excess); // checks activity_count_rule with runtime_activity_order_client::check_activity_count in store_cases::activity_collections_limit_rows_and_require_strict_byte_order
    let empty = activity_row_count_allowed(0);
    assert(empty);
    let result = activity_row_count_allowed(rows);
    assert(result <==> rows < 513);
}

pub fn check_activity_order(left: &[u8], right: &[u8]) {
    let first: &[u8] = &[b'a'; 1];
    let longer: &[u8] = &[b'a'; 2];
    assert(first@ =~= seq![b'a']);
    assert(longer@ =~= seq![b'a', b'a']);
    let prefix = activity_ids_ordered(first, longer);
    let equal = activity_ids_ordered(first, first);
    assert(prefix && !equal); // checks activity_order_rule with runtime_activity_order_client::check_activity_order in store_cases::activity_collections_limit_rows_and_require_strict_byte_order
    let reversed = activity_ids_ordered(longer, first);
    assert(!reversed);
    let result = activity_ids_ordered(left, right);
    assert(result ==> left@ != right@);
    assert(result && left@.len() >= right@.len() ==> exists|i: int|
        0 <= i < right@.len() && #[trigger] left@[i] < right@[i]);
    assert(result && left@.len() == right@.len() ==> exists|i: int|
        0 <= i < left@.len() && #[trigger] left@[i] < right@[i]
        && forall|j: int| 0 <= j < i ==> #[trigger] left@[j] == right@[j]);
}

}
