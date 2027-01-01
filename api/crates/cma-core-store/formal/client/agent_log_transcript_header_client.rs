use cma_core_store::agent_log_segments::transcript_materialize::header::{
    metadata_matches, source_index, start_matches, terminal_matches, visibility, End, Ending, Start,
};
use vstd::prelude::*;

verus! {

fn first_original_source_position_wins() {
    let positions = [4u64, 2u64, 4u64];
    let first = source_index(&positions, 4);
    let owner = source_index(&positions, 2);
    let missing = source_index(&positions, 6);
    assert(first == Some(0usize) && owner == Some(1usize) && missing == None); // checks transcript_source_index_rule with first_original_source_position_wins in agent_log_transcript_header::header_validates_unseen_facts_before_projecting_the_watermark
}

fn original_start_includes_its_model_and_origin() {
    proof {
        reveal_strlit("model-a");
        reveal_strlit("model-b");
    }
    let valid = start_matches(
        Start { sequence: 4, at: "time", origin: Some("origin"), model: Some("model-a") },
        Start { sequence: 4, at: "time", origin: Some("origin"), model: Some("model-a") },
    );
    let wrong = start_matches(
        Start { sequence: 4, at: "time", origin: Some("origin"), model: Some("model-a") },
        Start { sequence: 4, at: "time", origin: Some("origin"), model: Some("model-b") },
    );
    assert(valid && !wrong); // checks transcript_start_matches_rule with original_start_includes_its_model_and_origin in agent_log_transcript_header::header_validates_unseen_facts_before_projecting_the_watermark
}

fn metadata_must_describe_the_requested_turn() {
    let valid = metadata_matches(4, 4);
    let wrong = metadata_matches(4, 5);
    assert(valid && !wrong); // checks transcript_metadata_matches_rule with metadata_must_describe_the_requested_turn in agent_log_transcript_header::header_validates_unseen_facts_before_projecting_the_watermark
}

fn completed_source_can_retain_only_a_loss_qualified_failure() {
    let lost = terminal_matches(4, 4, End { at: "time", ending: Ending::Failed { class: "provider", detail: "lost" } },
        End { at: "time", ending: Ending::Completed }, true, 1);
    let intact = terminal_matches(4, 4, End { at: "time", ending: Ending::Failed { class: "provider", detail: "lost" } },
        End { at: "time", ending: Ending::Completed }, true, 0);
    let foreign = terminal_matches(4, 8, End { at: "time", ending: Ending::Completed },
        End { at: "time", ending: Ending::Completed }, true, 0);
    assert(lost && !intact && !foreign); // checks transcript_terminal_matches_rule with completed_source_can_retain_only_a_loss_qualified_failure in agent_log_transcript_header::completed_source_requires_recorded_loss_to_project_failure
}

fn watermark_controls_only_the_visible_terminal_and_metadata() {
    let early = visibility(Some(6), Some(7), 5, 2, 4);
    let exact = visibility(Some(6), Some(7), 7, 4, 4);
    assert(!early.metadata && early.active && early.echo_owner && exact.metadata && !exact.active && !exact.echo_owner); // checks transcript_visibility_rule with watermark_controls_only_the_visible_terminal_and_metadata in agent_log_transcript_header::header_validates_unseen_facts_before_projecting_the_watermark
}

}
