use cma_core_store::agent_log_segments::reads::routing::rules::{
    active_byte_count_matches, active_scan, page_side, sealed_scan_end, ActiveScan, PageSide,
};
use vstd::prelude::*;

verus! {

fn sealed_pages_stop_before_the_active_boundary() {
    let sealed = page_side(2, 8, 3, 5);
    let active = page_side(2, 8, 5, 5);
    let empty = page_side(7, 7, 8, 5);
    let complete = page_side(2, 4, 5, 5);
    assert((sealed matches PageSide::Sealed(3)) && active is Active && empty is Active && complete is Complete); // checks segment_page_side_rule with sealed_pages_stop_before_the_active_boundary in agent_log_segment_routing::routes_from_seals_to_requested_active_rows
}

fn sealed_scan_uses_the_smaller_cutoff() {
    let page_first = sealed_scan_end(3, 4);
    let seal_first = sealed_scan_end(8, 4);
    assert(page_first == 3 && seal_first == 4); // checks segment_sealed_scan_end_rule with sealed_scan_uses_the_smaller_cutoff in agent_log_segment_routing::routes_from_seals_to_requested_active_rows
}

fn active_scans_bind_the_proof_and_exact_range() {
    let page = active_scan(6, 7, 5, 9, 5, Some(41u64));
    let witness = active_scan(8, 7, 5, 9, 5, Some(41u64));
    let full = active_scan(6, 7, 5, 9, 5, None::<u64>);
    let empty = active_scan(6, 7, 5, 9, 0, None::<u64>);
    let skip = active_scan(6, 7, 5, 9, 0, Some(41u64));
    assert((page matches ActiveScan::ProvedPage { start: 6, end: 7, proof_start: 5, proof: 41 }) // checks segment_active_scan_rule with active_scans_bind_the_proof_and_exact_range in agent_log_segment_routing::uncertified_pages_charge_the_full_tail_and_only_visit_requested_rows
        && (witness matches ActiveScan::Witness { position: 9, proof_start: 5, proof: 41 })
        && (full matches ActiveScan::Full { start: 5, end: 9 })
        && empty is Empty && skip is Skip);
}

fn uncertified_tail_requires_the_exact_count() {
    let exact = active_byte_count_matches(90, 90);
    let short = active_byte_count_matches(89, 90);
    let extra = active_byte_count_matches(91, 90);
    assert(exact && !short && !extra); // checks segment_active_byte_count_rule with uncertified_tail_requires_the_exact_count in agent_log_segment_routing::uncertified_pages_charge_the_full_tail_and_only_visit_requested_rows
}

}
