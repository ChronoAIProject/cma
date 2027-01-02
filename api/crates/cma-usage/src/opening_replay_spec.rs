verus! {

pub open spec fn opening_claim_rule(
    sequence: u64, part: Option<i64>, kind: Option<&str>, held: bool,
    reason: Option<&str>, generation: i64, has_receipt: bool, result: OpeningClaim,
) -> bool {
    let opened = sequence == 1 && part == Some(-1i64)
        && (kind matches Some(tag) && tag@ == "stream_open"@)
        && !has_receipt && generation >= 1;
    let refused = held && (reason matches Some(code)
        && (code@ == "invalid_contract"@ || code@ == "produced_at_in_future"@));
    let recovering = held && (reason matches Some(code) && code@ == "opening_replay"@);
    let replay = opened && (refused || recovering) && generation < 4;
    let read_only = opened && recovering && generation >= 4;
    match result {
        OpeningClaim::Ordinary => !held,
        OpeningClaim::ReplayAfter(seconds) => replay && seconds == 30,
        OpeningClaim::ReceiptOnly => read_only,
        OpeningClaim::Hold => held && !replay && !read_only,
    }
}

}
