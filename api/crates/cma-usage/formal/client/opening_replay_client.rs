use cma_usage::opening_replay::{opening_claim, OpeningClaim};
use vstd::prelude::*;

verus! {

pub fn check_opening_claim(
    sequence: u64, part: Option<i64>, kind: Option<&str>, held: bool,
    reason: Option<&str>, generation: i64, has_receipt: bool,
) {
    let result = opening_claim(sequence, part, kind, held, reason, generation, has_receipt);
    let ghost opening = sequence == 1 && part == Some(-1i64)
        && (kind matches Some(tag) && tag@ == "stream_open"@)
        && !has_receipt && generation >= 1;
    let ghost refused = held && (reason matches Some(code)
        && (code@ == "invalid_contract"@ || code@ == "produced_at_in_future"@));
    let ghost recovering = held && (reason matches Some(code) && code@ == "opening_replay"@);
    assert(result == OpeningClaim::ReplayAfter(30i64) <==> opening && (refused || recovering) && generation <= 3); // checks opening_claim_rule as opening_claim with opening_replay_client::check_opening_claim in opening_replay_limits_resends_to_refused_unreceipted_first_events
    assert(result == OpeningClaim::ReceiptOnly <==> opening && recovering && generation >= 4);
    assert(result == OpeningClaim::Ordinary <==> !held);
    assert(held && (!opening || (!refused && !recovering) || (refused && generation >= 4)) ==> result == OpeningClaim::Hold);

    let first = opening_claim(1, Some(-1), Some("stream_open"), true, Some("invalid_contract"), 1, false);
    assert(first == OpeningClaim::ReplayAfter(30i64));
    let last = opening_claim(1, Some(-1), Some("stream_open"), true, Some("produced_at_in_future"), 3, false);
    assert(last == OpeningClaim::ReplayAfter(30i64));
    let spent = opening_claim(1, Some(-1), Some("stream_open"), true, Some("produced_at_in_future"), 4, false);
    assert(spent == OpeningClaim::Hold);
    let invalid = opening_claim(1, Some(-1), Some("stream_open"), true, Some("invalid_request"), 1, false);
    assert(invalid == OpeningClaim::Hold);
}

}
