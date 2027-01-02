use cma_usage::{measured_prepare_rules::*, sandbox_metrics::Range};
use vstd::prelude::*;
verus! {
pub fn cutoff_is_the_last_whole_minute_after_the_close_delay() {
    let before_delay = measured_prepare_boundary(119, 120);
    let before_minute = measured_prepare_boundary(179, 120);
    let exactly = measured_prepare_boundary(180, 120);
    assert(before_delay == 0 && before_minute == 0 && exactly == 60); // checks measured_prepare_boundary_rule as measured_prepare_boundary with measured_prepare_rules::cutoff_is_the_last_whole_minute_after_the_close_delay in measured_prepare_boundary::close_delay_precedes_the_minute_boundary
}

pub fn replay_respects_both_floors_and_the_forward_cursor() {
    let caught_up = measured_prepare_minute(2_595_600, 4_500, 2_595_480, 3_000, false);
    let normal = measured_prepare_minute(2_595_600, 4_500, 9_000, 3_000, false);
    let same_replay_point = measured_prepare_minute(2_595_600, 4_500, 4_500, 3_000, true);
    let open = measured_prepare_minute(2_595_600, 4_500, 2_595_480, 2_595_480, true);
    assert((caught_up matches Some(choice) && choice.minute == 4_500 && choice.replay) // checks measured_prepare_minute_rule as measured_prepare_minute with measured_prepare_rules::replay_respects_both_floors_and_the_forward_cursor in measured_prepare_boundary::automatic_replay_keeps_capture_floor_and_forward_order
        && (normal matches Some(choice) && choice.minute == 9_000 && !choice.replay)
        && (same_replay_point matches Some(choice) && choice.minute == 4_500 && !choice.replay)
        && open.is_none());
}


pub fn stored_binding_checks_its_actual_key_and_signed_revision() {
    proof { reveal_strlit("physical"); reveal_strlit("foreign"); }
    let decoded = MeasuredDecodedBinding { id: "binding", revision: i64::MAX as u64, physical_key: "physical" };
    let mut stored = MeasuredStoredBinding { id: Some("binding"), revision: Some(i64::MAX), physical_key: Some("physical") };
    let correct = measured_prepare_binding_header(&stored, &decoded);
    stored.physical_key = Some("foreign");
    let different = measured_prepare_binding_header(&stored, &decoded);
    let too_high = MeasuredDecodedBinding { id: "binding", revision: i64::MAX as u64 + 1, physical_key: "physical" };
    stored.physical_key = Some("physical");
    stored.revision = None;
    let missing = measured_prepare_binding_header(&stored, &too_high);
    assert(correct && !different && !missing); // checks measured_prepare_binding_header_rule as measured_prepare_binding_header with measured_prepare_rules::stored_binding_checks_its_actual_key_and_signed_revision in measured_prepare_boundary::binding_header_requires_exact_fields_and_signed_revision
}

pub fn a_mixed_runtime_overrides_a_missing_runtime() {
    proof { reveal_strlit("mixed_runtime_incarnations"); reveal_strlit("logical_runtime_missing"); }
    let mixed = measured_prepare_runtime_merge((Some("runtime"), Some(4)), (None, None));
    let missing = measured_prepare_runtime_merge((None, None), (Some("runtime"), None));
    let same = measured_prepare_runtime_merge((Some("runtime"), Some(4)), (Some("runtime"), Some(4)));
    assert(!mixed.use_incoming && (mixed.hold matches Some(reason) && reason@ == "mixed_runtime_incarnations"@) // checks measured_prepare_runtime_merge_rule as measured_prepare_runtime_merge with measured_prepare_rules::a_mixed_runtime_overrides_a_missing_runtime in measured_prepare_boundary::runtime_preserves_incarnation_and_hold_order
        && missing.use_incoming && (missing.hold matches Some(reason) && reason@ == "logical_runtime_missing"@)
        && same.use_incoming && same.hold.is_none());
}

pub fn a_home_with_a_new_generation_cannot_replace_the_retained_home() {
    proof { reveal_strlit("generation-1"); reveal_strlit("generation-2"); reveal_strlit("mixed_home_incarnations"); reveal_strlit("logical_home_missing"); }
    let mixed = measured_prepare_home_merge((Some("home"), Some("generation-1")), (Some("home"), Some("generation-2")));
    let missing = measured_prepare_home_merge((None, None), (Some("home"), None));
    let same = measured_prepare_home_merge((Some("home"), Some("generation-1")), (Some("home"), Some("generation-1")));
    assert(!mixed.use_incoming && (mixed.hold matches Some(reason) && reason@ == "mixed_home_incarnations"@) // checks measured_prepare_home_merge_rule as measured_prepare_home_merge with measured_prepare_rules::a_home_with_a_new_generation_cannot_replace_the_retained_home in measured_prepare_boundary::home_requires_the_original_generation
        && missing.use_incoming && (missing.hold matches Some(reason) && reason@ == "logical_home_missing"@)
        && same.use_incoming && same.hold.is_none());
}


pub fn a_home_conflict_wins_over_an_earlier_runtime_or_lifecycle_hold() {
    proof {
        reveal_strlit("runtime"); reveal_strlit("older-runtime");
        reveal_strlit("h0"); reveal_strlit("h1");
        reveal_strlit("mixed_home_incarnations"); reveal_strlit("mixed_runtime_incarnations");
    }
    let subject = MeasuredCaptureSubject { stream: "stream", owner: "owner", sandbox: "sandbox" };
    let capture = MeasuredLifecycleCapture {
        subject: MeasuredCaptureSubject { stream: "stream", owner: "owner", sandbox: "sandbox" },
        time: Range { from: 50, to: 80 },
        source_gap: true, running: true, disk_gib: 1,
        resource: MeasuredPrepareResource {
            runtime_id: Some("runtime"), runtime_generation: Some(4),
            home_id: Some("home"), home_generation: Some("h1"),
        },
    };
    let state = MeasuredLifecycleState {
        resource: MeasuredPrepareResource {
            runtime_id: Some("older-runtime"), runtime_generation: Some(2),
            home_id: Some("home"), home_generation: Some("h0"),
        },
        covered_until: 60, hold: None,
    };
    let step = measured_prepare_lifecycle_step(&subject, Range {from: 60, to: 120}, state, &capture);
    proof {
        if let Some(actual) = &step {
            let (runtime, home) = choose |runtime: MeasuredResourceMerge, home: MeasuredResourceMerge|
                #[trigger] measured_capture_resources_rule(&capture, state.resource, actual.state.resource, runtime, home);
            assert(!runtime.use_incoming && !home.use_incoming);
        }
    }
    assert(step matches Some(actual) && actual.compute == Some(Range { from: 60, to: 80 }) // checks measured_prepare_lifecycle_step_rule as measured_prepare_lifecycle_step with measured_prepare_rules::a_home_conflict_wins_over_an_earlier_runtime_or_lifecycle_hold in measured_prepare_boundary::capture_keeps_original_resource_hold_order
        && (actual.state.hold matches Some(reason) && reason@ == "mixed_home_incarnations"@));
}

pub fn an_uncovered_minute_is_held_even_without_captures() {
    let subject = MeasuredCaptureSubject { stream: "stream", owner: "owner", sandbox: "sandbox" };
    let captures: &[MeasuredLifecycleCapture<'_>] = &[];
    let incomplete = measured_prepare_lifecycle(&subject, Range { from: 60, to: 120 }, captures);
    let complete = measured_prepare_lifecycle(&subject, Range { from: 60, to: 60 }, captures);
    assert((incomplete matches Some(actual) && (actual.hold matches Some(reason) && reason@ == "lifecycle_incomplete"@)) // checks measured_prepare_lifecycle_rule as measured_prepare_lifecycle with measured_prepare_rules::an_uncovered_minute_is_held_even_without_captures in measured_prepare_boundary::lifecycle_rejects_foreign_and_overrides_earlier_holds_at_minute_end
        && (complete matches Some(actual) && actual.hold.is_none()));
}

pub fn source_namespace_and_owner_remain_exact() {
    proof { reveal_strlit("namespace"); reveal_strlit("foreign"); }
    let expected = MeasuredPrepareSource { epoch: "epoch", owner: "owner", namespace: "namespace" };
    let foreign = MeasuredPrepareSource { epoch: "epoch", owner: "owner", namespace: "foreign" };
    let good = measured_prepare_source(&expected, &expected);
    let wrong = measured_prepare_source(&expected, &foreign);
    assert(good && !wrong); // checks measured_prepare_source_rule as measured_prepare_source with measured_prepare_rules::source_namespace_and_owner_remain_exact in measured_prepare_boundary::allocated_stream_must_keep_its_source_scope
}

pub fn negative_control_revisions_are_corrupt_but_zero_is_valid() {
    let earliest = measured_prepare_revision(0);
    let negative = measured_prepare_revision(-1);
    assert(earliest == Some(0) && negative.is_none()); // checks measured_prepare_revision_rule as measured_prepare_revision with measured_prepare_rules::negative_control_revisions_are_corrupt_but_zero_is_valid in measured_prepare_boundary::observer_revision_preserves_zero_and_rejects_negative_values
}

pub fn a_full_inventory_has_no_slot_for_another_bridge() {
    let existing = measured_prepare_inventory(64, false);
    let over = measured_prepare_inventory(65, false);
    let full = measured_prepare_inventory(64, true);
    let space = measured_prepare_inventory(63, true);
    assert(existing && !over && !full && space); // checks measured_prepare_inventory_rule as measured_prepare_inventory with measured_prepare_rules::a_full_inventory_has_no_slot_for_another_bridge in measured_prepare_boundary::inventory_bounds_distinguish_existing_rows_from_bridge_insertion
}

fn bridge_resource(generation: &str) -> (resource: MeasuredPrepareResource<'_>)
    ensures resource.runtime_id == Some("runtime"), resource.runtime_generation == Some(4),
        resource.home_id == Some("home"), resource.home_generation == Some(generation),
{
    MeasuredPrepareResource {
        runtime_id: Some("runtime"), runtime_generation: Some(4),
        home_id: Some("home"), home_generation: Some(generation),
    }
}

pub fn only_the_requested_resource_dimension_is_compared() {
    proof { reveal_strlit("h0"); reveal_strlit("h1"); }
    let old = bridge_resource("h0");
    let next = bridge_resource("h1");
    let runtime = measured_bridge_resource_match(old, next, false);
    let home = measured_bridge_resource_match(old, next, true);
    assert(runtime && !home); // checks measured_bridge_resource_match_rule as measured_bridge_resource_match with measured_prepare_rules::only_the_requested_resource_dimension_is_compared in measured_prepare_boundary::bridge_matches_the_exact_requested_resource
}

pub fn any_retained_capture_can_supply_the_matching_resource() {
    proof { reveal_strlit("h0"); reveal_strlit("h1"); }
    let old = [bridge_resource("h0"), bridge_resource("h1")];
    let found = measured_prepare_retained_resource(&old, bridge_resource("h1"), true);
    let missing = measured_prepare_retained_resource(&[], bridge_resource("h1"), true);
    assert(found && !missing); // checks measured_prepare_retained_resource_rule as measured_prepare_retained_resource with measured_prepare_rules::any_retained_capture_can_supply_the_matching_resource in measured_prepare_boundary::retained_capture_can_supply_residual_resource_authority
}

pub fn residual_resource_merge_still_precedes_rejecting_a_foreign_bridge() {
    proof { reveal_strlit("physical"); reveal_strlit("foreign"); reveal_strlit("h0"); reveal_strlit("h1"); }
    let binding = MeasuredPrepareBridgeBinding { id: "binding", physical_key: "physical", sandbox: "sandbox", owner: "owner" };
    let foreign = MeasuredPrepareBridgeBinding { id: "binding", physical_key: "foreign", sandbox: "sandbox", owner: "owner" };
    let current = bridge_resource("h0");
    let incoming = bridge_resource("h1");
    let retained = [bridge_resource("h1")];
    let rejected = measured_prepare_bridge(&binding, &foreign, current, incoming, &retained, true);
    let accepted = measured_prepare_bridge(&binding, &binding, current, incoming, &retained, true);
    assert(rejected.merge_resource && !rejected.retain_proof && accepted.merge_resource && accepted.retain_proof); // checks measured_prepare_bridge_rule as measured_prepare_bridge with measured_prepare_rules::residual_resource_merge_still_precedes_rejecting_a_foreign_bridge in measured_prepare_boundary::bridge_residual_merge_precedes_final_identity_refusal
}

pub fn source_window_stops_at_the_next_minute() {
    let end = measured_prepare_endpoint(900, 60);
    let large = measured_prepare_endpoint(0xffff_ffff_ffff_ffc3, 60);
    assert(end == 960 && large == 0xffff_ffff_ffff_ffff); // checks measured_prepare_endpoint_rule as measured_prepare_endpoint with measured_prepare_rules::source_window_stops_at_the_next_minute in measured_prepare_boundary::source_query_covers_exactly_one_minute
}

pub fn query_padding_keeps_the_original_window() {
    let early = measured_prepare_query_range(60);
    let normal = measured_prepare_query_range(300);
    assert(early.from == 0 && early.to == 240 && normal.from == 180 && normal.to == 480); // checks measured_prepare_query_range_rule as measured_prepare_query_range with measured_prepare_rules::query_padding_keeps_the_original_window in measured_prepare_boundary::observation_query_keeps_original_padding
}

pub fn binding_scope_requires_both_coordinates() {
    proof { reveal_strlit("ours"); reveal_strlit("theirs"); reveal_strlit("owner"); reveal_strlit("other"); }
    let good = measured_prepare_local_binding("ours", "owner", "ours", "owner");
    let foreign = measured_prepare_local_binding("ours", "owner", "theirs", "owner");
    let wrong_owner = measured_prepare_local_binding("ours", "owner", "ours", "other");
    assert(good && !foreign && !wrong_owner); // checks measured_prepare_local_binding_rule as measured_prepare_local_binding with measured_prepare_rules::binding_scope_requires_both_coordinates in measured_prepare_boundary::binding_scope_requires_the_sandbox_and_owner
}

pub fn segment_search_keeps_the_first_match_after_the_cursor() {
    proof { reveal_strlit("match"); reveal_strlit("unrelated"); }
    let bridges = ["unrelated", "match", "unrelated", "match"];
    let first = measured_prepare_next_segment("match", &bridges, 0);
    let next = measured_prepare_next_segment("match", &bridges, 2);
    let none = measured_prepare_next_segment("match", &bridges, 4);
    assert(first == Some(1) && next == Some(3) && none.is_none()); // checks measured_prepare_next_segment_rule as measured_prepare_next_segment with measured_prepare_rules::segment_search_keeps_the_first_match_after_the_cursor in measured_prepare_boundary::bridge_segments_keep_retained_order_without_foreign_ids
}

pub fn clipped_segments_never_end_before_their_start() {
    let open = measured_prepare_segment(30, None, 75, 60, 80);
    let empty = measured_prepare_segment(30, Some(45), 75, 60, 80);
    let closed = measured_prepare_segment(30, Some(105), 75, 45, 80);
    let open_interval = open.from == 60 && open.to == 75;
    let empty_interval = empty.from == 60 && empty.to == 60;
    let closed_interval = closed.from == 45 && closed.to == 80;
    assert(open_interval && empty_interval && closed_interval); // checks measured_prepare_segment_rule as measured_prepare_segment with measured_prepare_rules::clipped_segments_never_end_before_their_start in measured_prepare_boundary::segment_clipping_preserves_open_and_empty_interval_behavior
}

pub fn matching_segments_preserve_every_bridge_in_order() {
    proof { reveal_strlit("match"); reveal_strlit("unrelated"); }
    let candidates = ["unrelated", "match", "unrelated", "match"];
    let selected = measured_prepare_segment_indices("match", &candidates);
    assert(selected@.contains(1) && selected@.contains(3) && !selected@.contains(0) && !selected@.contains(2)); // checks measured_prepare_segment_indices_rule as measured_prepare_segment_indices with measured_prepare_rules::matching_segments_preserve_every_bridge_in_order in measured_prepare_boundary::indices_preserve_all_matching_bridge_rows_in_order
}

}
