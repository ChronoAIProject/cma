use cma_core_store::agent_capacity_recovery::observations::rules::{Outcome, Stage};
use cma_core_store::agent_log_segments::writer_plan::AppendCapacity;
use cma_core_store::agent_worker_transaction::adoption_witness::rules::State;
use cma_core_store::agent_worker_transaction::pending_adoption::selection::rules::*;
use vstd::prelude::*;

verus! {

fn only_a_pending_witness_concerns_another_publication() {
    let own = concerns_adoption(true, false, false);
    let marked = concerns_adoption(false, true, true);
    let unmarked = concerns_adoption(false, true, false);
    let settled = concerns_adoption(false, false, true);
    assert(own && marked && !unmarked && !settled); // checks adoption_concern_rule with adoption_selection_client::only_a_pending_witness_concerns_another_publication in adoption_selection::only_a_pending_witness_concerns_another_publication
}

fn every_stored_witness_has_its_step() {
    let replayed = stored_step(7, 7, State::Published, true, true);
    let staged = stored_step(7, 7, State::Admitted, false, true);
    let segmented = stored_step(7, 7, State::Admitted, true, true);
    let retired = stored_step(7, 7, State::Retired, false, true);
    let replaced = stored_step(6, 7, State::Retired, false, true);
    let settled = stored_step(6, 7, State::Published, false, true);
    let over = stored_step(6, 7, State::Admitted, false, false);
    assert(replayed is Replay && staged is Restage && segmented is Refuse && retired is Refuse && replaced is Replace && settled is Continue && over is Continue); // checks adoption_stored_step_rule with adoption_selection_client::every_stored_witness_has_its_step in adoption_selection::every_stored_witness_has_its_step
}

fn only_a_permitting_witness_is_replaced() {
    let allowed = replacement_allowed(true, true, true);
    let other = replacement_allowed(false, true, true);
    let off = replacement_allowed(true, false, true);
    let refused = replacement_allowed(true, true, false);
    assert(allowed && !other && !off && !refused); // checks adoption_takeover_rule with adoption_selection_client::only_a_permitting_witness_is_replaced in adoption_selection::only_a_permitting_witness_is_replaced
}

fn a_new_adoption_needs_every_condition() {
    let fresh = fresh_adoption(true, Some(3u64), false, true, true);
    let unread = fresh_adoption::<u64>(true, None, false, true, true);
    let other = fresh_adoption(false, Some(3u64), false, true, true);
    let segmented = fresh_adoption(true, Some(3u64), true, true, true);
    let off = fresh_adoption(true, Some(3u64), false, false, true);
    let settled = fresh_adoption(true, Some(3u64), false, true, false);
    assert(fresh == Some(3u64) && unread is None && other is None && segmented is None && off is None && settled is None); // checks adoption_fresh_rule with adoption_selection_client::a_new_adoption_needs_every_condition in adoption_selection::a_new_adoption_needs_every_condition
}

fn a_replaced_witness_never_ends_ordinary() {
    let ordinary = ordinary_continues::<u64>(None);
    let replaced = ordinary_continues(Some(3u64));
    assert(ordinary && !replaced); // checks adoption_ordinary_rule with adoption_selection_client::a_replaced_witness_never_ends_ordinary in adoption_selection::a_replaced_witness_never_ends_ordinary
}

fn only_a_recorded_publication_is_replayed() {
    let recorded = replay_recorded(Some(3u64));
    let unknown = replay_recorded::<u64>(None);
    assert(recorded && !unknown); // checks adoption_replay_rule with adoption_selection_client::only_a_recorded_publication_is_replayed in adoption_selection::only_a_recorded_publication_is_replayed
}

fn both_sides_name_the_event() {
    let absent = recorded_event::<u64>(None, None);
    let stored = recorded_event(Some(4), Some(9u64));
    let unwitnessed = recorded_event(None, Some(9u64));
    let unpublished = recorded_event::<u64>(Some(4), None);
    assert(absent is Absent && stored == EventProof::Stored(4, 9u64) && unwitnessed is Refused && unpublished is Refused); // checks adoption_event_rule with adoption_selection_client::both_sides_name_the_event in adoption_selection::both_sides_name_the_event
}

fn only_the_ordinary_budget_adopts() {
    let normal = ordinary_capacity(AppendCapacity::Normal);
    let stop = ordinary_capacity(AppendCapacity::StopOrFailure);
    let delete = ordinary_capacity(AppendCapacity::Delete);
    assert(normal && !stop && !delete); // checks adoption_capacity_rule with adoption_selection_client::only_the_ordinary_budget_adopts in adoption_selection::only_the_ordinary_budget_adopts
}

fn every_selection_is_counted_once() {
    let selected = selection_count(Some(true));
    let skipped = selection_count(Some(false));
    let failed = selection_count(None);
    assert(selected == (Stage::Eligible, Outcome::Observed) && skipped == (Stage::Skipped, Outcome::Observed) && failed == (Stage::Blocked, Outcome::Refused)); // checks adoption_count_rule with adoption_selection_client::every_selection_is_counted_once in adoption_selection::every_selection_is_counted_once
}

}
