use cma_usage::{
    discovery_authority_matches, discovery_full_page, discovery_minute, discovery_positions,
    usage_export::EvidenceError,
};
use vstd::prelude::*;

verus! {

fn check_discovery_minute() {
    let rounded = discovery_minute(61);
    assert(rounded == Ok(120)); // checks discovery_minute_rule as export_discovery_minute with check_discovery_minute in measured_usage::measured_discovery_preserves_authority_and_start
    let boundary = discovery_minute(60);
    let overflow = discovery_minute(u64::MAX - 58);
    assert(boundary == Ok(60) && overflow == Err(EvidenceError::Corrupt));
}

fn check_discovery_authority(start: u64) {
    let actual = discovery_authority_matches("ns", "issuer", "ns", "issuer", start);
    assert(actual <==> start % 60 == 0); // checks discovery_authority_rule as export_discovery_authority with check_discovery_authority in measured_usage::measured_discovery_preserves_authority_and_start
    let exact = discovery_authority_matches("ns", "issuer", "ns", "issuer", 120);
    let unaligned = discovery_authority_matches("ns", "issuer", "ns", "issuer", 121);
    assert(exact && !unaligned);
}

fn check_discovery_positions() {
    let start = discovery_positions(120, 180);
    assert(start.next == 180 && start.replay == 180 && !start.replay_turn); // checks discovery_positions_rule as export_discovery_positions with check_discovery_positions in measured_usage::measured_discovery_preserves_authority_and_start
    let floor = discovery_positions(180, 120);
    assert(floor.next == 180 && floor.replay == 180 && !floor.replay_turn);
}

fn check_discovery_page(count: usize) {
    let full = discovery_full_page(count);
    assert(full <==> count >= 32); // checks discovery_page_rule as export_discovery_page with check_discovery_page in measured_usage::measured_discovery_preserves_authority_and_start
    let last = discovery_full_page(31);
    let more = discovery_full_page(32);
    assert(!last && more);
}

}
