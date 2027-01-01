use cma_types::{SandboxId, SubjectId};
use cma_usage::{sandbox_metrics::MetricsError, sandbox_usage::{SandboxUsage, UsageEvent, UsageEventKind, UsageTotals}, *};
use vstd::prelude::*;

verus! {

fn refuses_start_before_day() {
    let earlier = check_bucket_start(100, 99);
    assert(earlier matches Err(MetricsError::Unavailable)); // checks bucket_start_rule as bucket_coverage_start with allocation_bucket_coverage_client::refuses_start_before_day in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let start = check_bucket_start(100, 100);
    assert(start == Ok(()));
}

fn only_nonempty_contained_ranges_pass() {
    let day = Range { from: 100, to: 200 };
    let full = check_bucket_range(day, Range { from: 100, to: 200 });
    assert(full == Ok(())); // checks bucket_range_rule as bucket_coverage_range with allocation_bucket_coverage_client::only_nonempty_contained_ranges_pass in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let empty = check_bucket_range(day, Range { from: 200, to: 200 });
    let outside = check_bucket_range(day, Range { from: 100, to: 201 });
    assert(empty matches Err(MetricsError::Unavailable));
    assert(outside matches Err(MetricsError::Unavailable));
}

fn prepared_cut_tracks_revision_or_closed_day() {
    let at_end = Some(BoundarySource { queried_to: 200, scope_valid: true });
    let same = bucket_prepared(200, 5, 5, 185, at_end);
    assert(same); // checks bucket_prepared_rule as bucket_coverage_prepared with allocation_bucket_coverage_client::prepared_cut_tracks_revision_or_closed_day in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let newer = bucket_prepared(200, 5, 6, 199, at_end);
    let closed = bucket_prepared(200, 5, 6, 200, at_end);
    assert(!newer && closed);
}

fn cached_prefix_needs_continuity_and_live_coverage() {
    let boundary = Some(BoundarySource { queried_to: 160, scope_valid: true });
    let accepted = retained_projection_prefix(true, boundary, 165, 160, 5, 5);
    assert(accepted); // checks projection_prefix_rule as bucket_coverage_cached with allocation_bucket_coverage_client::cached_prefix_needs_continuity_and_live_coverage in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let missing_continuity = retained_projection_prefix(false, boundary, 165, 160, 5, 5);
    let newer = retained_projection_prefix(true, boundary, 165, 160, 5, 6);
    assert(!missing_continuity && !newer);
}

fn delta_prefix_returns_original_revision() {
    let boundary = Some(BoundarySource { queried_to: 160, scope_valid: true });
    let accepted = retained_delta_prefix((true, true), true, boundary, 200, 160, 5, 6);
    assert(accepted == Some(5)); // checks delta_prefix_rule as bucket_coverage_delta with allocation_bucket_coverage_client::delta_prefix_returns_original_revision in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let changed = retained_delta_prefix((true, false), true, boundary, 200, 160, 5, 6);
    let duplicate = retained_delta_prefix((true, true), true, boundary, 200, 160, 5, 5);
    assert(changed.is_none() && duplicate.is_none());
}

fn only_later_discontinuity_falls_back() {
    let later = baseline_change((5, true), (6, false));
    assert(later == Ok(false)); // checks baseline_change_rule as bucket_coverage_baseline with allocation_bucket_coverage_client::only_later_discontinuity_falls_back in allocation_bucket_coverage::retained_day_covers_only_compatible_source_heads
    let same = baseline_change((5, true), (5, false));
    let restored = baseline_change((5, false), (6, true));
    assert(same matches Err(MetricsError::Unavailable));
    assert(restored matches Err(MetricsError::Unavailable));
}

fn compare_original_amount_fields() {
    let original = Allocation { running: true, cpu_millis: 50, memory_mib: 64, disk_gib: 2 };
    let changed = Allocation { running: true, cpu_millis: 50, memory_mib: 65, disk_gib: 2 };
    let same = same_allocation(&original, &original);
    assert(same);
    let different = same_allocation(&original, &changed);
    assert(!different); // checks allocation_equality_rule as bucket_coverage_allocation with allocation_bucket_coverage_client::compare_original_amount_fields in allocation_bucket_coverage::retained_day_covers_only_compatible_source_heads
}

fn boundary_starts_at_first_event_ending_after_day() {
    let cut = boundary_event_selected(100, 100);
    assert(!cut); // checks boundary_event_rule as bucket_coverage_event_cut with allocation_bucket_coverage_client::boundary_starts_at_first_event_ending_after_day in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
    let after = boundary_event_selected(100, 101);
    assert(after);
}

fn boundary_size_keeps_the_last_permitted_byte() {
    let exact = validate_boundary_payload_size(2_097_152);
    assert(exact == Ok(())); // checks boundary_payload_size_rule as bucket_coverage_size with allocation_bucket_coverage_client::boundary_size_keeps_the_last_permitted_byte in allocation_bucket_coverage::malformed_boundary_envelopes_cannot_borrow_another_summary
    let excess = validate_boundary_payload_size(2_097_153);
    assert(excess matches Err(MetricsError::Busy));
}

fn partial_boundary_envelope_is_present() {
    let missing = boundary_is_absent(false, false);
    assert(missing); // checks boundary_is_absent_rule as bucket_coverage_absent with allocation_bucket_coverage_client::partial_boundary_envelope_is_present in allocation_bucket_coverage::malformed_boundary_envelopes_cannot_borrow_another_summary
    let hash = boundary_is_absent(false, true);
    let payload = boundary_is_absent(true, false);
    assert(!hash && !payload);
}

fn mismatched_boundary_binding_refuses() {
    let exact = validate_boundary_binding("one", "one");
    assert(exact == Ok(()));
    proof { reveal_strlit("one"); reveal_strlit("two"); }
    assert("one"@[0] != "two"@[0]);
    let different = validate_boundary_binding("one", "two");
    assert(different matches Err(MetricsError::Unavailable)); // checks boundary_binding_rule as bucket_coverage_binding with allocation_bucket_coverage_client::mismatched_boundary_binding_refuses in allocation_bucket_coverage::malformed_boundary_envelopes_cannot_borrow_another_summary
}

fn live_row() -> (row: SandboxUsage)
    ensures
        row.sandbox_id.0@ == "sandbox"@, row.owner.0@ == "owner"@,
        row.status@ == "active"@, row.revision == 6, row.last_observed_at == 200,
        row.created_at == 100, row.tracking_started_at == 100,
        row.source_seq == 7, row.source_revision == 4, row.complete_lifecycle,
{
    SandboxUsage {
        sandbox_id: SandboxId("sandbox".to_owned()), owner: SubjectId("owner".to_owned()),
        name: String::new(), status: "active".to_owned(),
        allocation: Allocation { running: true, cpu_millis: 50, memory_mib: 64, disk_gib: 2 },
        created_at: 100, tracking_started_at: 100, last_observed_at: 200,
        source_seq: 7, source_revision: 4, revision: 6,
        has_started: true, complete_lifecycle: true,
        totals: UsageTotals {
            uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0,
        },
    }
}

fn event_at(
    owner: &str, revision: u64, from: u64, to: u64,
) -> (event: UsageEvent)
    ensures
        event.sandbox_id.0@ == "sandbox"@, event.owner.0@ == owner@,
        event.revision == revision, event.started_at == from, event.ended_at == to,
{
    let allocation = Allocation { running: true, cpu_millis: 50, memory_mib: 64, disk_gib: 2 };
    UsageEvent {
        sandbox_id: SandboxId("sandbox".to_owned()), owner: SubjectId(owner.to_owned()),
        revision, source_seq: 7, kind: UsageEventKind::Checkpoint, started_at: from, ended_at: to,
        allocation: allocation.clone(), next_allocation: allocation, status: String::new(),
        quantity: UsageTotals {
            uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0,
        },
    }
}

fn retained_source_refuses_a_foreign_owner() {
    let live = live_row();
    proof { reveal_strlit("foreign"); reveal_strlit("owner"); }
    assert("foreign"@.len() != "owner"@.len());
    let mut bucket = RetainedCoverage {
        source: AllocationSource {
            sandbox: "sandbox", owner: "foreign", created: 100, tracking: 100,
            observed: 190, revision: 5, sequence: 6, source_revision: 3,
            complete_lifecycle: true, allocation: &live.allocation,
        },
        projected_tail: 0,
    };
    let foreign = retained_source(&bucket, &live);
    assert(foreign matches Err(MetricsError::Unavailable)); // checks retained_source_rule as bucket_coverage_source with allocation_bucket_coverage_client::retained_source_refuses_a_foreign_owner in allocation_bucket_coverage::retained_day_covers_only_compatible_source_heads
    bucket.source.owner = "owner";
    let valid = retained_source(&bucket, &live);
    assert(valid == Ok(None));
}

fn closed_coverage_refuses_a_projected_tail() {
    let live = live_row();
    let mut bucket = RetainedCoverage {
        source: AllocationSource {
            sandbox: "sandbox", owner: "owner", created: 100, tracking: 100,
            observed: 200, revision: 5, sequence: 6, source_revision: 3,
            complete_lifecycle: true, allocation: &live.allocation,
        },
        projected_tail: 1,
    };
    let day = Range { from: 100, to: 200 };
    let tail = historical_coverage(&bucket, &live, day, 199, Some(200), false);
    assert(!tail); // checks historical_coverage_rule as bucket_coverage_historical with allocation_bucket_coverage_client::closed_coverage_refuses_a_projected_tail in allocation_bucket_coverage::retained_day_covers_only_compatible_source_heads
    bucket.projected_tail = 0;
    let exact = historical_coverage(&bucket, &live, day, 199, Some(200), false);
    assert(exact);
}

fn boundary_scope_compares_original_event_owner(state: &SandboxUsage, observed: [UsageEvent; 1]) {
    let singleton = &observed[..];
    let result = retained_event_scope(state, singleton);
    let ghost same = observed@[0].sandbox_id.0@ == state.sandbox_id.0@
        && observed@[0].owner.0@ == state.owner.0@;
    proof {
        assert(singleton@ =~= observed@);
        if same {
            assert forall |i: int| 0 <= i < singleton@.len() implies
                #[trigger] event_has_scope(state, &singleton@[i])
            by {
                assert(i == 0);
            }
        } else if result {
            assert(event_has_scope(state, &singleton@[0]));
        }
    }
    assert(result <==> same); // checks retained_event_scope_rule as bucket_coverage_scope with allocation_bucket_coverage_client::boundary_scope_compares_original_event_owner in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
    let no_events = retained_event_scope(state, &[]);
    assert(no_events);
    let live = live_row();
    let event = event_at("foreign", 6, 190, 200);
    let events = [event];
    let slice = &events[..];
    let foreign = retained_event_scope(&live, slice);
    proof {
        reveal_strlit("foreign");
        reveal_strlit("owner");
        assert(slice@ =~= events@);
        assert("foreign"@.len() != "owner"@.len());
        if foreign {
            assert(event_has_scope(&live, &slice@[0]));
        }
    }
    assert(!foreign);
}

fn captured_boundary_retains_cutoff_and_event_order() {
    let live = live_row();
    let events = [event_at("owner", 4, 100, 100), event_at("owner", 5, 100, 190),
        event_at("owner", 6, 190, 200)];
    let boundary = capture_boundary(&live, &events, 100, 200);
    assert(boundary.source.queried_to == 200); // checks boundary_capture_rule as bucket_coverage_capture with allocation_bucket_coverage_client::captured_boundary_retains_cutoff_and_event_order in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
    proof {
        let original = events@;
        let predicate = |event: UsageEvent| event.ended_at > 100;
        assert(original =~= seq![original[0], original[1], original[2]]);
        reveal_with_fuel(Seq::filter, 5);
        assert(original.filter(predicate) =~= seq![original[1], original[2]]);
        assert forall |i: int| 0 <= i < original.len() implies
            #[trigger] event_has_scope(&live, &original[i]) by {
            assert(i == 0 || i == 1 || i == 2);
        }
    }
    assert(boundary.source.scope_valid);
    assert(boundary.events@.len() == 2);
    assert(boundary.events@[0].revision == 5 && boundary.events@[1].revision == 6);
    let foreign = [event_at("foreign", 6, 190, 200)];
    let missing = capture_boundary(&live, &foreign, 100, 200);
    proof {
        reveal_strlit("foreign");
        reveal_strlit("owner");
        assert("foreign"@.len() != "owner"@.len());
        if missing.source.scope_valid {
            assert(event_has_scope(&live, &foreign@[0]));
        }
    }
    assert(!missing.source.scope_valid && missing.events@.len() == 0);
}

fn expanded_boundary_keeps_original_revision_and_owner() {
    let live = live_row();
    let event = BoundaryEvent {
        revision: 6, kind: UsageEventKind::Checkpoint, started_at: 190, ended_at: 200,
        allocation: Allocation { running: true, cpu_millis: 50, memory_mib: 64, disk_gib: 2 },
    };
    let input = [event];
    let rows = expand_boundary(&live, &input);
    assert(rows@.len() == 1);
    assert(rows@[0].revision == 6); // checks boundary_expansion_rule as bucket_coverage_expansion with allocation_bucket_coverage_client::expanded_boundary_keeps_original_revision_and_owner in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
    assert(rows@[0].owner == live.owner && rows@[0].started_at == 190 && rows@[0].ended_at == 200);
    let empty = expand_boundary(&live, &[]);
    assert(empty@.len() == 0);
}

fn overlap_starts_before_the_previous_watermark() {
    let overlaps = append_overlaps(190, &[event_at("owner", 6, 189, 200)]);
    assert(overlaps); // checks append_overlap_rule as bucket_coverage_overlap with allocation_bucket_coverage_client::overlap_starts_before_the_previous_watermark in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let adjacent = append_overlaps(190, &[event_at("owner", 6, 190, 200)]);
    assert(!adjacent);
}

fn append_input_rejects_the_prior_revision() {
    let live = live_row();
    let repeated = valid_appended_input(&live, 5, &[event_at("owner", 5, 190, 200)]);
    assert(!repeated); // checks appended_input_rule as bucket_coverage_append_input with allocation_bucket_coverage_client::append_input_rejects_the_prior_revision in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    let next = valid_appended_input(&live, 5, &[event_at("owner", 6, 190, 200)]);
    assert(next);
}

fn boundary_prefix_refuses_duplicate_revisions() {
    let bounds = PrefixBounds {
        day: Range { from: 100, to: 200 },
        cutoff: 150,
        observed: 180,
        revision: 5,
    };
    let source = BoundarySource { queried_to: 180, scope_valid: true };
    let event = BoundaryEvent {
        revision: 5, kind: UsageEventKind::Checkpoint, started_at: 100, ended_at: 140,
        allocation: Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 0 },
    };
    let later = BoundaryEvent {
        revision: 5, kind: UsageEventKind::Checkpoint, started_at: 140, ended_at: 150,
        allocation: Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 0 },
    };
    let accepted = validate_retained_prefix(bounds, source, &[event.clone()]);
    assert(accepted == Ok(()));
    let duplicate = validate_retained_prefix(bounds, source, &[event, later]);
    assert(duplicate matches Err(MetricsError::Unavailable)); // checks validate_prefix_rule as bucket_coverage_prefix_fields with allocation_bucket_coverage_client::boundary_prefix_refuses_duplicate_revisions in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
}

fn append_overlap_requires_full_read_only_after_validation(
    state: &SandboxUsage, events: [UsageEvent; 1], previous: u64, observed: u64,
) {
    let result = appended_replay(state, previous, observed, &events);
    let ghost valid = events@[0].sandbox_id.0@ == state.sandbox_id.0@
        && previous < events@[0].revision <= state.revision
        && events@[0].started_at <= events@[0].ended_at <= state.last_observed_at;
    assert(!valid ==> result is Refuse); // checks appended_replay_rule as bucket_coverage_append with allocation_bucket_coverage_client::append_overlap_requires_full_read_only_after_validation in allocation_bucket_coverage::coverage_preserves_stored_scope_and_the_exact_append_cut
    assert(valid && events@[0].started_at < observed ==> result is FullRead);
    assert(valid && events@[0].started_at >= observed ==> result is Replay);
    let live = live_row();
    let repeated = appended_replay(&live, 5, 190, &[event_at("owner", 5, 189, 200)]);
    assert(repeated is Refuse);
    let next = appended_replay(&live, 5, 190, &[event_at("owner", 6, 190, 200)]);
    assert(next is Replay);
}
}
