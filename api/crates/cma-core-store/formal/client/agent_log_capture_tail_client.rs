use cma_core_store::agent_log_segments::capture_tail::rules::{
    latest_after_scan, latest_anchor, latest_identity, preview_count, LatestAfterScan, LatestAnchor,
};
use vstd::prelude::*;

verus! {

fn latest_anchor_keeps_the_signed_point_and_original_proof_start() {
    let active = latest_anchor(7, 5);
    let first = latest_anchor(5, 5);
    let sealed = latest_anchor(4, 5);
    assert((active matches LatestAnchor::Active { position: 7, first: 5 }) // checks capture_latest_anchor_rule with latest_anchor_keeps_the_signed_point_and_original_proof_start in agent_log_capture_tail::latest_point_uses_the_exact_active_or_sealed_anchor
        && (first matches LatestAnchor::Active { position: 5, first: 5 })
        && (sealed matches LatestAnchor::Sealed(4)));
}

fn latest_point_belongs_to_the_agent_and_its_conversation_position() {
    proof {
        reveal_strlit("agt_fixture");
        reveal_strlit("agt_other");
    }
    let valid = latest_identity("agt_fixture", "agt_fixture", 7, 7);
    let stale = latest_identity("agt_fixture", "agt_fixture", 7, 6);
    let foreign = latest_identity("agt_fixture", "agt_other", 7, 7);
    assert(valid && !stale && !foreign); // checks capture_latest_identity_rule with latest_point_belongs_to_the_agent_and_its_conversation_position in agent_log_capture_tail::latest_point_uses_the_exact_active_or_sealed_anchor
}

fn preview_reserves_one_probe_row() {
    let zero = preview_count(0);
    let count = preview_count(8);
    let overflow = preview_count(usize::MAX);
    assert(zero == Some(1usize) && count == Some(9usize) && overflow == None); // checks capture_preview_count_rule with preview_reserves_one_probe_row in agent_log_capture_tail::active_scan_keeps_the_latest_original_row_and_checks_totals
}

fn empty_active_scan_reads_only_for_nonempty_history() {
    let latest = latest_after_scan(Some(9u64), 9);
    let empty = latest_after_scan(None::<u64>, 0);
    let sealed = latest_after_scan(None::<u64>, 9);
    assert((latest matches LatestAfterScan::Keep(Some(9))) // checks capture_latest_after_scan_rule with empty_active_scan_reads_only_for_nonempty_history in agent_log_capture_tail::active_scan_keeps_the_latest_original_row_and_checks_totals
        && (empty matches LatestAfterScan::Keep(None))
        && sealed is Read);
}

}
