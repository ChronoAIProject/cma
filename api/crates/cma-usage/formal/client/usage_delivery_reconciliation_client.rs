use cma_usage::usage_delivery_reconciliation::*;
use vstd::prelude::*;

verus! {

pub fn ordered_cursor_reads(first: &str, second: &str) {
    let reads = cursor_digest_reads(9, 5, Some(first), Some(second));
    assert(reads.0 matches Some((sequence, digest)) && sequence == 9 && digest@ == first@); // checks cursor_digest_reads_rule as cursor_digest_reads with usage_delivery_reconciliation::ordered_cursor_reads in usage_delivery_reconciliation::cursor_reads_both_heads_in_order_and_stops_on_the_first_mismatch
    assert(reads.1 matches Some((sequence, digest)) && sequence == 5 && digest@ == second@);
    let missing = cursor_digest_reads(0, 5, None, Some(second));
    assert(missing.0.is_none());
}

pub fn exact_cursor_digest(expected: &str, stale: &str)
    requires expected@ != stale@,
{
    let accepted = check_cursor_digest(expected, Some(expected));
    assert(accepted == Ok(()));
    let stale = check_cursor_digest(expected, Some(stale));
    assert(stale == Err(CursorInspectionError::Conflict)); // checks check_cursor_digest_rule as check_cursor_digest with usage_delivery_reconciliation::exact_cursor_digest in usage_delivery_reconciliation::cursor_reads_both_heads_in_order_and_stops_on_the_first_mismatch
    let absent = check_cursor_digest(expected, None);
    assert(absent == Err(CursorInspectionError::Conflict));
}

pub fn bounded_delivery_retry(generation: i64, requested: Option<u64>, jitter: u8) {
    let first = retry_seconds(1, None, 7);
    assert(first == 7) by { // checks delivery_retry_seconds_rule as delivery_retry_seconds with usage_delivery_reconciliation::bounded_delivery_retry in usage_delivery_reconciliation::retry_delay_preserves_generation_jitter_and_server_bounds
        vstd::arithmetic::power2::lemma2_to64();
    }
    let limited = retry_seconds(2, Some(3601), 0);
    assert(limited == 3600);
    let general = retry_seconds(generation, requested, jitter);
    assert(general <= 3600);
}

}
