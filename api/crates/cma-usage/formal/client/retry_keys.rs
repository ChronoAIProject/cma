use cma_usage::retry_keys::{decoded_minute, retry_due_at, retry_stem_end, signed_minute};
use vstd::prelude::*;

verus! {

pub fn check_retry_stem() {
    let end = retry_stem_end(&[b'a', b'/', b'z', b'/', b'/']);
    assert(end == 3); // checks retry_stem_rule as completeness_retry_stem with check_retry_stem in completeness_retry_keys::keeps_stored_minute_and_prefix_boundaries
    let all_slashes = retry_stem_end(&[b'/', b'/']);
    assert(all_slashes == 0);
    let unchanged = retry_stem_end(&[b'a']);
    assert(unchanged == 1);
}

pub fn check_signed_minute() {
    let signed = signed_minute(i64::MAX as u64);
    assert(signed == Some(i64::MAX)); // checks signed_minute_rule as completeness_signed_minute with check_signed_minute in completeness_retry_keys::keeps_stored_minute_and_prefix_boundaries
    let refused = signed_minute(i64::MAX as u64 + 1);
    assert(refused.is_none());
}

pub fn check_decoded_minute() {
    let decoded = decoded_minute(Some(0));
    assert(decoded == Some(0)); // checks decoded_minute_rule as completeness_decoded_minute with check_decoded_minute in completeness_retry_keys::keeps_stored_minute_and_prefix_boundaries
    let malformed = decoded_minute(None);
    assert(malformed.is_none());
    let negative = decoded_minute(Some(-1));
    assert(negative.is_none());
}

fn check_due_at() {
    let last = retry_due_at(i64::MAX - 60_000, 60);
    assert(last == (i64::MAX, false)); // checks retry_due_rule as completeness_retry_due with check_due_at in completeness_retry_keys::applies_the_retry_delay_in_milliseconds
    let wrapped = retry_due_at(i64::MAX - 59_999, 60);
    assert(wrapped == (i64::MIN, true));
}
}
