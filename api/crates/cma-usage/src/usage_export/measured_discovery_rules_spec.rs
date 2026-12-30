use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn discovery_minute_rule(at: u64, result: Result<u64, EvidenceError>) -> bool {
    match result {
        Ok(minute) => {
            &&& at as int + 59 <= u64::MAX
            &&& minute % 60 == 0
            &&& at <= minute
            &&& (minute as int) < at as int + 60
        },
        Err(error) => error is Corrupt && at as int + 59 > u64::MAX,
    }
}

pub open spec fn discovery_authority_rule(
    namespace: &str, issuer: &str, expected_namespace: &str, expected_issuer: &str,
    start: u64, matches: bool,
) -> bool {
    matches <==> namespace.spec_bytes() == expected_namespace.spec_bytes()
        && issuer.spec_bytes() == expected_issuer.spec_bytes() && start % 60 == 0
}

pub open spec fn discovery_positions_rule(
    authority_start: u64, source_start: u64, result: MeasuredPositions,
) -> bool {
    &&& result.next >= authority_start && result.next >= source_start
    &&& (result.next == authority_start || result.next == source_start)
    &&& result.replay == result.next
    &&& !result.replay_turn
}

pub open spec fn discovery_page_rule(count: usize, full: bool) -> bool {
    full <==> count >= 32
}

}
