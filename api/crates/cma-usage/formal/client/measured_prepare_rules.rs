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

}
