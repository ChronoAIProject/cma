#[path = "authority.rs"]
mod authority;

use cma_service_auth::retry_after::{
    keep_first, remaining_parts, retains_first, retry_delay_seconds, rounded_seconds,
};
use vstd::prelude::*;

verus! {

pub fn check_retry_duration(delay: u128, elapsed: u128)
    requires delay <= u64::MAX as u128 * 1_000_000_000 + 999_999_999,
{
    let (seconds, nanoseconds) = remaining_parts(delay, elapsed);
    let ghost nanos = seconds as int * 1_000_000_000 + nanoseconds as int;
    let ghost expected = if delay >= elapsed { delay as int - elapsed as int } else { 0 };
    assert(nanos == expected && nanoseconds < 1_000_000_000); // checks retry_duration_rule as retry-duration with check_retry_duration in retry_remaining_preserves_the_maximum_and_subsecond_borrow
}

pub fn retry_duration_literals() {
    let maximum_seconds = u64::MAX as u128 * 1_000_000_000;
    let maximum = remaining_parts(maximum_seconds + 999_999_999, 0);
    let borrowed = remaining_parts(maximum_seconds, 1);
    let expired = remaining_parts(1, 2);
    let below_maximum = u64::MAX - 1;
    assert(maximum == (u64::MAX, 999_999_999));
    assert(borrowed == (below_maximum, 999_999_999));
    assert(expired == (0, 0));
}

pub fn check_retry_order(first_ns: u128, second_ns: u128) {
    let selected = keep_first(first_ns, second_ns);
    assert(selected == !(first_ns < second_ns)); // checks retains_first as retry-order with check_retry_order in later_compares_full_remaining_delay_and_keeps_the_first_on_a_tie

    let before = keep_first(1_500_000_000, 1_500_000_001);
    let tied = keep_first(1_500_000_000, 1_500_000_000);
    let after = keep_first(1_500_000_001, 1_500_000_000);
    assert(!before && tied && after);
}

proof fn check_retry_order_boundaries() {
    assert(retains_first(0, 0, true));
    assert(retains_first(0, 1, false));
    assert(!retains_first(0, 0, false));
    assert(!retains_first(0, 1, true));
    let below_max = (u128::MAX - 1) as u128;
    assert(below_max as int + 1 == u128::MAX as int);
    assert(retains_first(u128::MAX, below_max, true));
    assert(retains_first(below_max, u128::MAX, false));
}

}

#[path = "prefix.rs"]
mod prefix;

verus! {

pub fn check_retry_rounding(seconds: u64, fractional: bool) {
    let actual = rounded_seconds(seconds, fractional);
    let ghost expected = if seconds == 0 {
        1
    } else if fractional && seconds < u64::MAX {
        (seconds as int + 1) as u64
    } else {
        seconds
    };
    assert(actual == expected); // checks retry_delay_seconds as retry_rounding with check_retry_rounding in retry_seconds_rounds_up_with_a_floor_and_saturates_at_the_maximum
}

proof fn check_retry_rounding_literals() {
    assert(retry_delay_seconds(0, false, 1));
    assert(!retry_delay_seconds(0, true, 2));
    assert(retry_delay_seconds(1, false, 1));
    assert(retry_delay_seconds(1, true, 2));
    assert(!retry_delay_seconds(1, true, 3));
    let below_max = (u64::MAX - 1) as u64;
    assert(below_max as int + 1 == u64::MAX as int);
    assert(retry_delay_seconds(below_max, false, below_max));
    assert(retry_delay_seconds(below_max, true, u64::MAX));
    assert(retry_delay_seconds(u64::MAX, true, u64::MAX));
    assert(!retry_delay_seconds(u64::MAX, true, below_max));
}

}

#[path = "evidence_client.rs"]
mod evidence;

verus! {

pub fn check_unique_bearer_suffix(count: usize, header: &[u8], prefix: bool) {
    use cma_service_auth::unique_bearer_suffix;
    let exact: &[u8] = &[b'B', b'e', b'a', b'r', b'e', b'r', b' ', b'x', b'y'];
    let malformed: &[u8] = &[b'b', b'e', b'a', b'r', b'e', b'r', b' ', b'x', b'y'];
    assert(exact@.skip(7) =~= seq![b'x', b'y']);
    let one = unique_bearer_suffix(1, exact, false);
    let two = unique_bearer_suffix(2, exact, false);
    let bad = unique_bearer_suffix(1, malformed, false);
    assert((one matches Some(token) && token@ =~= seq![b'x', b'y']) && two is None && bad is None); // checks unique_bearer_suffix_rule as unique-bearer-suffix with check_unique_bearer_suffix in authority::bearer_header_bounds
    let checked = unique_bearer_suffix(count, header, prefix);
    assert(checked is Some ==> count == 1);
}

pub fn check_bearer_header_bounds() {
    let input: &[u8] = &[102, 111, 111, 32, 98, 97, 114];
    assert(input@[3] == 32);
    let whitespace = cma_service_auth::accepts_token(input, false);
    assert(!whitespace); // checks bearer_token_rule as bearer-token with check_bearer_header_bounds in authority::bearer_header_bounds
    let short = cma_service_auth::accepts_token(b"", false);
    assert(!short);
    let bearer = cma_service_auth::accepts_token(&[102], false);
    assert(bearer);
    let unprefixed_key = cma_service_auth::accepts_token(&[102], true);
    assert(!unprefixed_key);
}

pub fn bearer_header_requires_the_literal_scheme() {
    let header: &[u8] = &[b'B', b'e', b'a', b'r', b'e', b'r', b' ', b'x'];
    let accepted = cma_service_auth::accepts_bearer_header(header, false);
    assert(accepted); // checks bearer_header_rule as bearer-header with bearer_header_requires_the_literal_scheme in authority::bearer_header_bounds
    let malformed: &[u8] = &[b'b', b'e', b'a', b'r', b'e', b'r', b' ', b'x'];
    let refused = cma_service_auth::accepts_bearer_header(malformed, false);
    assert(!refused);
}

}

#[path = "principals.rs"]
mod principals;
#[path = "lookup.rs"]
mod lookup;

#[path = "browser_session.rs"]
mod browser_session;

#[path = "signing_key_custody.rs"]
mod signing_key_custody;

#[path = "nyx_endpoint.rs"]
mod nyx_endpoint;

#[path = "session_view.rs"]
mod session_view;
