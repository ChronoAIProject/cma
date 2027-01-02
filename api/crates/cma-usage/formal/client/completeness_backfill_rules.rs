use cma_usage::completeness_backfill_rules::*;
use vstd::prelude::*;

verus! {

pub fn due_retry_takes_its_turn_or_the_incomplete_tail() {
    let next = backfill_minute_choice(120, Some(60), Some(false), 180);
    let retry = backfill_minute_choice(120, Some(60), Some(true), 180);
    let tail = backfill_minute_choice(120, Some(60), Some(false), 179);
    let missing = backfill_minute_choice(120, None, Some(true), 179);
    let saturated = backfill_minute_choice(u64::MAX - 1, Some(60), None, u64::MAX);
    assert(next == (120, false) && retry == (60, true) && tail == (60, true) && missing == (120, false) && saturated.0 as int == u64::MAX as int - 1 && !saturated.1); // checks backfill_minute_choice_rule as backfill_minute_choice with completeness_backfill_rules::due_retry_takes_its_turn_or_the_incomplete_tail in completeness_publication::backfill_keeps_minute_order
}

pub fn retry_does_not_advance_the_progress_cursor() {
    let retry = backfill_progress(120, 60, true);
    let next = backfill_progress(120, 180, false);
    assert(retry == (120, false) && next == (180, true)); // checks backfill_progress_rule as backfill_progress with completeness_backfill_rules::retry_does_not_advance_the_progress_cursor in completeness_publication::backfill_keeps_minute_order
}


pub fn retained_progress_requires_a_nonnegative_signed_cursor() {
    let empty = backfill_cursor(None, 121);
    let malformed = backfill_cursor(Some(None), 121);
    let negative = backfill_cursor(Some(Some(-1)), 121);
    let existing = backfill_cursor(Some(Some(180)), 121);
    assert(empty == Some(120) && malformed.is_none() && negative.is_none() && existing == Some(180)); // checks backfill_cursor_rule as backfill_cursor with completeness_backfill_rules::retained_progress_requires_a_nonnegative_signed_cursor in completeness_publication::backfill_keeps_minute_order
}

pub fn birth_scope_needs_complete_lifecycle_evidence() {
    let covered = backfill_scope_start(120, 121, 180, true);
    let held = backfill_scope_start(120, 121, 180, false);
    let exact = backfill_scope_start(120, 120, 180, false);
    let empty = backfill_scope_start(120, 180, 180, true);
    assert(covered == (121, false) && held == (121, true) && exact == (120, false) && empty == (180, true)); // checks backfill_scope_start_rule as backfill_scope_start with completeness_backfill_rules::birth_scope_needs_complete_lifecycle_evidence in completeness_publication::backfill_keeps_minute_order
}

pub fn fence_uses_signed_coordinates_and_preserves_disabled_state() {
    let enabled = backfill_fence_coordinates(true, 7, Some(6), 11);
    let too_large = backfill_fence_coordinates(true, 7, Some(i64::MAX as u64 + 1), 11);
    let disabled = backfill_fence_coordinates(false, u64::MAX, Some(u64::MAX), u64::MAX);
    assert((enabled matches Ok(Some(plan)) && plan.source_revision == 7 && plan.projected_revision == Some(6) && plan.sequence == 11) && too_large.is_err() && (disabled matches Ok(None))); // checks backfill_fence_coordinates_rule as backfill_fence_coordinates with completeness_backfill_rules::fence_uses_signed_coordinates_and_preserves_disabled_state in completeness_publication::backfill_keeps_minute_order
}

pub fn source_page_preserves_namespace_and_bound() {
    let enabled = backfill_source_page(true, "namespace", "last");
    let disabled = backfill_source_page(false, "namespace", "last");
    assert((enabled matches Some((namespace, cursor, limit)) && namespace@ == "namespace"@ && cursor@ == "last"@ && limit == 32) && disabled.is_none()); // checks backfill_source_page_rule as backfill_source_page with completeness_backfill_rules::source_page_preserves_namespace_and_bound in completeness_publication::backfill_keeps_minute_order
}

pub fn pending_read_starts_at_the_next_revision_only() {
    let next = backfill_prefix_successor(8, 10);
    let caught_up = backfill_prefix_successor(10, 10);
    let at_limit = backfill_prefix_successor(u64::MAX, u64::MAX);
    assert(next == Some(9) && caught_up.is_none() && at_limit.is_none()); // checks backfill_prefix_successor_rule as backfill_prefix_successor with completeness_backfill_rules::pending_read_starts_at_the_next_revision_only in completeness_publication::backfill_keeps_minute_order
}

pub fn pending_capture_names_the_exact_projected_revision() {
    let linked = backfill_pending_link(Some(8), 8);
    let unrelated = backfill_pending_link(Some(7), 8);
    let absent = backfill_pending_link(None, 8);
    assert(linked && !unrelated && !absent); // checks backfill_pending_link_rule as backfill_pending_link with completeness_backfill_rules::pending_capture_names_the_exact_projected_revision in completeness_publication::backfill_keeps_minute_order
}

pub fn multipart_read_needs_a_predecessor_after_the_open_record() {
    let predecessor = backfill_previous_part(5);
    let no_usage = backfill_previous_part(2);
    let no_record = backfill_previous_part(0);
    assert(predecessor == Some(4) && no_usage.is_none() && no_record.is_none()); // checks backfill_previous_part_rule as backfill_previous_part with completeness_backfill_rules::multipart_read_needs_a_predecessor_after_the_open_record in completeness_publication::backfill_keeps_minute_order
}


pub fn disabling_backfill_skips_the_actual_stream() {
    let enabled = backfill_run(true, "stream");
    let disabled = backfill_run(false, "stream");
    assert((enabled matches Some(id) && id@ == "stream"@) && disabled.is_none()); // checks backfill_run_rule as backfill_run with completeness_backfill_rules::disabling_backfill_skips_the_actual_stream in completeness_publication::backfill_keeps_minute_order
}

pub fn only_an_incomplete_projection_reads_future_overlap() {
    let caught_up = backfill_overlap_read(true, 8, 120);
    let open = backfill_overlap_read(false, 8, 120);
    assert(caught_up.is_none() && open == Some((8, 120))); // checks backfill_overlap_read_rule as backfill_overlap_read with completeness_backfill_rules::only_an_incomplete_projection_reads_future_overlap in completeness_publication::backfill_keeps_minute_order
}


pub fn observed_overlap_prevents_publication() {
    let open = backfill_prefix_allowed::<u64>(&None);
    let blocked = backfill_prefix_allowed(&Some(7u64));
    assert(open && !blocked); // checks backfill_prefix_allowed_rule as backfill_prefix_allowed with completeness_backfill_rules::observed_overlap_prevents_publication in completeness_publication::backfill_keeps_minute_order
}

}
