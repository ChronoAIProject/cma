use cma_sandbox_adapter::connection::{metadata_refresh_delay, metadata_token_is_fresh};
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn check_metadata_token_freshness(order: Ordering) {
    let fresh = metadata_token_is_fresh(order);
    assert(!fresh == (order is Equal || order is Greater)); // checks metadata_freshness_rule with check_metadata_token_freshness in metadata_token_expires_at_the_refresh_deadline
    let before = metadata_token_is_fresh(Ordering::Less);
    let at = metadata_token_is_fresh(Ordering::Equal);
    let after = metadata_token_is_fresh(Ordering::Greater);
    assert(before && !at && !after);
}

pub fn check_metadata_refresh_delay(lease: u64) {
    let delay = metadata_refresh_delay(lease);
    let ghost exact = match delay {
        Some(value) => value > 0 && value <= 86_340 && value as int + 60 == lease as int,
        None => lease < 61 || lease > 86_400,
    };
    assert(exact); // checks metadata_refresh_delay_rule with check_metadata_refresh_delay in metadata_token_expires_at_the_refresh_deadline
    let too_short = metadata_refresh_delay(60);
    let minimum = metadata_refresh_delay(61);
    let maximum = metadata_refresh_delay(86_400);
    let oversized = metadata_refresh_delay(86_401);
    assert(too_short.is_none() && minimum == Some(1) && maximum == Some(86_340) && oversized.is_none());
}

}
