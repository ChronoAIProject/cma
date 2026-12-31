use cma_core_store::agent_log_segments::capture_legacy::preview_rules::{
    preview_absence, preview_route, preview_row, reply_turn, PreviewRoute, ReplyEvidence,
};
use vstd::prelude::*;

verus! {

fn preview_route_preserves_the_limit_and_prior_read_charge() {
    let short = preview_route(128, 128, 3, 5);
    let long = preview_route(129, 128, 3, 5);
    let invalid = preview_route(129, 128, 5, 3);
    assert(short is Complete && (long matches PreviewRoute::Suffix(Some(2))) && (invalid matches PreviewRoute::Suffix(None))); // checks legacy_preview_route_rule with preview_route_preserves_the_limit_and_prior_read_charge in agent_log_legacy_preview::complete_preview_reads_until_the_exact_absence_witness
}

fn only_the_final_offset_can_be_absent() {
    let exact = preview_absence(5, 5);
    let earlier = preview_absence(4, 5);
    assert(exact && !earlier); // checks legacy_preview_absence_rule with only_the_final_offset_can_be_absent in agent_log_legacy_preview::complete_preview_reads_until_the_exact_absence_witness
}

fn preview_requires_the_exact_agent_and_next_source_position() {
    proof {
        reveal_strlit("agt_fixture");
        reveal_strlit("agt_other");
    }
    let exact = preview_row("agt_fixture", "agt_fixture", 4, 5, 5);
    let extra = preview_row("agt_fixture", "agt_fixture", 5, 5, 6);
    let wrong = preview_row("agt_fixture", "agt_other", 4, 5, 5);
    assert(exact && !extra && !wrong); // checks legacy_preview_row_rule with preview_requires_the_exact_agent_and_next_source_position in agent_log_legacy_preview::complete_preview_reads_until_the_exact_absence_witness
}

fn reply_uses_the_first_matching_assistant_evidence() {
    let evidence = [
        ReplyEvidence { sequence: 7, turn: 4 }, ReplyEvidence { sequence: 8, turn: 3 },
        ReplyEvidence { sequence: 8, turn: 6 },
    ];
    assert(evidence@.len() == 3);
    assert(evidence@[0].sequence == 7 && evidence@[0].turn == 4);
    assert(evidence@[1].sequence == 8 && evidence@[1].turn == 3);
    assert(evidence@[2].sequence == 8 && evidence@[2].turn == 6);
    let found = reply_turn(&evidence, 8);
    let missing = reply_turn(&evidence, 9);
    assert(found == Some((1usize, 3u64)) && missing == None); // checks legacy_preview_reply_rule with reply_uses_the_first_matching_assistant_evidence in agent_log_legacy_preview::suffix_keeps_the_exact_latest_reply_and_reads_the_idle_boundary
}

}
