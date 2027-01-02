use cma_types::{SandboxId, SubjectId};
use cma_usage::sandbox_usage::{SandboxUsage, UsageEvent, UsageEventKind, UsageTotals};
use cma_usage::{sandbox_metrics::MetricsError, *};
use vstd::prelude::*;

verus! {

fn refuses_payload_above_exact_read_cap() {
    let exact = validate_summary_length(2_097_152, true);
    assert(exact == Ok(()));
    let past = validate_summary_length(2_097_153, true);
    assert(past == Err(MetricsError::Unavailable)); // checks stored_summary_length_rule as bucket_publication_payload with allocation_bucket_publication_client::refuses_payload_above_exact_read_cap in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let writer = validate_summary_length(2_097_153, false);
    assert(writer == Err(MetricsError::Busy));
}

fn distinguishes_legacy_projection_tags() {
    let old = is_current_projection(StoredProjectionVersion::Int32(2));
    assert(!old); // checks current_projection_rule as bucket_publication_version with allocation_bucket_publication_client::distinguishes_legacy_projection_tags in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let other = is_current_projection(StoredProjectionVersion::Other);
    let recent = is_current_projection(StoredProjectionVersion::Int32(3));
    assert(other && recent);
    let absent = is_current_projection(StoredProjectionVersion::Missing);
    assert(!absent);
}

fn requires_the_original_schema_version() {
    let current = check_bucket_schema_version(Some(1));
    assert(current == Ok(())); // checks schema_version_rule as bucket_publication_schema with allocation_bucket_publication_client::requires_the_original_schema_version in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let absent = check_bucket_schema_version(None);
    let other = check_bucket_schema_version(Some(2));
    assert(absent == Err(MetricsError::Unavailable) && other == Err(MetricsError::Unavailable));
}

fn requires_a_present_typed_integer() {
    let exact = validate_stored_integer(Some(7), 7);
    assert(exact == Ok(())); // checks stored_integer_rule as bucket_publication_integer with allocation_bucket_publication_client::requires_a_present_typed_integer in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let absent = validate_stored_integer(None, 7);
    let wrong = validate_stored_integer(Some(8), 7);
    assert(absent == Err(MetricsError::Unavailable) && wrong == Err(MetricsError::Unavailable));
}

fn keeps_against_an_exact_nonnegative_binary_value() {
    let negative_zero = finite_nonnegative_amount(0x8000_0000_0000_0000);
    assert(negative_zero); // checks finite_nonnegative_amount_rule as bucket_publication_finite_amount with allocation_bucket_publication_client::keeps_against_an_exact_nonnegative_binary_value in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let infinity = finite_nonnegative_amount(0x7ff0_0000_0000_0000);
    let negative = finite_nonnegative_amount(0x8000_0000_0000_0001);
    let positive = finite_nonnegative_amount(1);
    assert(!infinity && !negative && positive);
}

fn preserves_the_exact_expected_hour() {
    let window = Range { from: 0, to: 7_200 };
    let exact = check_hour_slot(0, window, Range { from: 3_600, to: 7_200 }, 1);
    assert(exact == Ok(())); // checks summary_header_rule as bucket_publication_hour with allocation_bucket_publication_client::preserves_the_exact_expected_hour in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let drift = check_hour_slot(0, window, Range { from: 3_601, to: 7_200 }, 1);
    assert(drift == Err(MetricsError::Unavailable));
}

fn rejects_a_summary_with_the_wrong_hour_count() {
    let range = Range { from: 0, to: 7_200 };
    let exact = check_hour_count(range, 2);
    assert(exact == Ok(())); // checks summary_hour_count_rule as bucket_publication_hour_count with allocation_bucket_publication_client::rejects_a_summary_with_the_wrong_hour_count in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let missing = check_hour_count(range, 1);
    assert(missing == Err(MetricsError::Unavailable));
}

fn keeps_a_zero_duration_event_at_the_query_start() {
    let query = Range { from: 10, to: 20 };
    let at_start = raw_event_intersects(query, Range { from: 10, to: 10 });
    assert(at_start); // checks raw_event_intersection_rule as bucket_publication_materialize_intersection with allocation_bucket_publication_client::keeps_a_zero_duration_event_at_the_query_start in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
    let ended = raw_event_intersects(query, Range { from: 0, to: 10 });
    let after = raw_event_intersects(query, Range { from: 20, to: 21 });
    assert(!ended && !after);
}

fn refuses_unknown_seconds_in_a_complete_summary() {
    let full = Range { from: 0, to: 60 };
    let valid = validate_summary_period(full, 0, 60, true);
    assert(valid == Ok(()));
    let unknown = validate_summary_period(full, 1, 0, true);
    assert(unknown == Err(MetricsError::Unavailable)); // checks summary_period_rule as bucket_publication_period with allocation_bucket_publication_client::refuses_unknown_seconds_in_a_complete_summary in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let exceed = validate_summary_period(full, 0, 61, false);
    assert(exceed == Err(MetricsError::Unavailable));
}

fn a_later_window_advances_to_its_exact_endpoint() {
    let next = advance_expectation(10, 20, Range { from: 10, to: 20 });
    assert(next == Ok(20)); // checks expectation_advance_rule as bucket_publication_expectation_advance with allocation_bucket_publication_client::a_later_window_advances_to_its_exact_endpoint in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let gap = advance_expectation(9, 20, Range { from: 10, to: 20 });
    let overlap = advance_expectation(11, 20, Range { from: 10, to: 20 });
    assert(gap == Err(MetricsError::Unavailable) && overlap == Err(MetricsError::Unavailable));
}

fn clips_expectations_to_the_actual_created_at() {
    let clipped = expectation_start(Range { from: 100, to: 200 }, 150);
    assert(clipped == 150); // checks expectation_start_rule as bucket_publication_expectation_start with allocation_bucket_publication_client::clips_expectations_to_the_actual_created_at in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let after = expectation_start(Range { from: 100, to: 200 }, 201);
    assert(after == 200);
}

fn finish_requires_full_coverage() {
    let incomplete = finish_expectations(19, 20);
    assert(incomplete == Err(MetricsError::Unavailable)); // checks expectation_finish_rule as bucket_publication_expectation_finish with allocation_bucket_publication_client::finish_requires_full_coverage in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let full = finish_expectations(20, 20);
    assert(full == Ok(()));
}

fn compares_the_actual_bson_string() {
    let exact = optional_text_matches(Some("same"), "same");
    assert(exact); // checks optional_text_matches_rule as bucket_publication_optional_text with allocation_bucket_publication_client::compares_the_actual_bson_string in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let absent = optional_text_matches(None, "same");
    assert(!absent);
}

fn admission_checks_the_page_bound_before_emptiness() {
    let exact = admit_bucket_read(200, Range { from: 0, to: 86_400 });
    assert(exact is Query); // checks bucket_publication_admission_rule as bucket_publication_read_admission with allocation_bucket_publication_client::admission_checks_the_page_bound_before_emptiness in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let excess_empty = admit_bucket_read(201, Range { from: 0, to: 0 });
    let empty = admit_bucket_read(0, Range { from: 0, to: 1 });
    assert(excess_empty is Busy && empty is Empty);
}

fn one_partial_day_uses_one_boundary_date() {
    let window = plan_bucket_dates(Range { from: 1, to: 2 });
    assert(window.first_partial == Some(0) && window.last_partial.is_none()); // checks bucket_dates_rule as bucket_publication_dates with allocation_bucket_publication_client::one_partial_day_uses_one_boundary_date in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let day = plan_bucket_dates(Range { from: 0, to: 86_400 });
    assert(day.first_partial.is_none() && day.last_partial.is_none());
}

fn queries_summary_before_partial_days() {
    let dates = BucketDates {
        first_seen_day: 0, end_exclusive: 5, first_partial: Some(0), last_partial: None,
    };
    let passes = bucket_cursor_plan(&dates);
    assert(passes@.len() == 2 && passes@[0] is Summary); // checks bucket_cursor_rule as bucket_publication_cursor with allocation_bucket_publication_client::queries_summary_before_partial_days in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    assert(passes@[1] is Partial);
    let full_day = BucketDates {
        first_seen_day: 0, end_exclusive: 86_400, first_partial: None, last_partial: None,
    };
    let summary = bucket_cursor_plan(&full_day);
    assert(summary@.len() == 1 && summary@[0] is Summary);
}

fn accepts_the_last_byte_and_rejects_the_next() {
    let exact = append_page_bytes(67_108_863, 1);
    assert(exact == Ok(67_108_864)); // checks bucket_page_bytes_rule as bucket_publication_page_bytes with allocation_bucket_publication_client::accepts_the_last_byte_and_rejects_the_next in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let past = append_page_bytes(67_108_864, 1);
    assert(past == Err(MetricsError::Busy));
}

fn refuses_a_duplicate_bucket_key() {
    let new = confirm_bucket_insert(false);
    assert(new == Ok(())); // checks bucket_insert_rule as bucket_publication_duplicate with allocation_bucket_publication_client::refuses_a_duplicate_bucket_key in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let previous = confirm_bucket_insert(true);
    assert(previous == Err(MetricsError::Unavailable));
}

fn validates_aligned_covered_materialization() {
    let window = Range { from: 0, to: 3_600 };
    let exact = plan_materialization_range(window, 86_400, 100_000);
    assert(exact is Accept); // checks materialization_range_rule as bucket_publication_materialize_range with allocation_bucket_publication_client::validates_aligned_covered_materialization in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let beyond = plan_materialization_range(window, 86_401, 100_000);
    let too_many = plan_materialization_range(window, 86_400, 100_001);
    assert(beyond is Refuse && too_many is Refuse);
}

fn compares_distinct_event_kinds() {
    use cma_usage::sandbox_usage::UsageEventKind::*;
    let duplicate = same_event_kind(Checkpoint, Checkpoint);
    assert(duplicate); // checks event_kind_equality_rule as bucket_publication_event_kind with allocation_bucket_publication_client::compares_distinct_event_kinds in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let changed = same_event_kind(Checkpoint, StateChanged);
    assert(!changed);
}


fn publication_keeps_an_already_longer_bucket() {
    let allocation = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 7 };
    let current = PublicationRow {
        owner: "owner", created_at: 0, tracking_started_at: 0, revision: 5, observed_at: 100,
        source_seq: 7, source_revision: 3, lifecycle_complete: true, allocation: &allocation,
        coverage: Range { from: 0, to: 200 },
    };
    let mut next = PublicationRow { coverage: Range { from: 0, to: 100 }, ..current };
    let retained = plan_publication(&current, &next);
    assert(retained matches Ok(plan) && plan is Keep); // checks publication_plan_rule as bucket_publication_plan with allocation_bucket_publication_client::publication_keeps_an_already_longer_bucket in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    next.revision = 4;
    let backwards = plan_publication(&current, &next);
    assert(backwards matches Err(MetricsError::Unavailable));
}

fn summary_requires_aligned_coverage_and_ordered_source_times() {
    let mut row = SummaryMetadata {
        version: 1, day: 0, revision: 5, coverage: Range { from: 0, to: 3_600 },
        sandbox_id: "sandbox", owner: "owner", created_at: 10, tracking_started_at: 20, observed_at: 30,
    };
    proof { reveal_strlit("sandbox"); reveal_strlit("owner"); }
    let valid = validate_summary_metadata(&row);
    assert(valid == Ok(())); // checks summary_metadata_rule as bucket_publication_metadata with allocation_bucket_publication_client::summary_requires_aligned_coverage_and_ordered_source_times in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    row.tracking_started_at = 31;
    let impossible = validate_summary_metadata(&row);
    assert(impossible == Err(MetricsError::Unavailable));
}

fn summary_needs_the_exact_owner_field_and_no_hours() {
    let expected = SummaryKey {
        key: "sandbox:0", sandbox_id: "sandbox", owner: "owner", day: 0, revision: 5, cutoff: 3_600,
    };
    let exact = StoredSummaryKey {
        key: Some("sandbox:0"), sandbox_id: Some("sandbox"), owner: Some("owner"),
        day: Some(0), revision: Some(5), cutoff: Some(3_600),
    };
    let good = validate_summary_key(expected, exact, 0);
    assert(good == Ok(())); // checks summary_key_rule as bucket_publication_summary_key with allocation_bucket_publication_client::summary_needs_the_exact_owner_field_and_no_hours in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let expected = SummaryKey {
        key: "sandbox:0", sandbox_id: "sandbox", owner: "owner", day: 0, revision: 5, cutoff: 3_600,
    };
    let missing = StoredSummaryKey {
        key: Some("sandbox:0"), sandbox_id: Some("sandbox"), owner: None,
        day: Some(0), revision: Some(5), cutoff: Some(3_600),
    };
    let bad = validate_summary_key(expected, missing, 0);
    assert(bad == Err(MetricsError::Unavailable));
}

fn accepts_the_original_group_and_refuses_the_first_excess_row() {
    let query = Range { from: 1, to: 3_600 };
    let ids = ["sandbox"];
    let allowed = validate_page_row(&ids, "sandbox", query, 0, 30, &ids);
    assert(allowed == Ok(())); // checks bucket_page_row_rule as bucket_publication_page_row with allocation_bucket_publication_client::accepts_the_original_group_and_refuses_the_first_excess_row in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
    let capped = validate_page_row(&ids, "sandbox", query, 0, 31, &ids);
    assert(capped == Err(MetricsError::Unavailable));
}

fn refuses_a_backward_boundary_cut() {
    let prior = PriorBoundary { source: BoundarySource { queried_to: 40, scope_valid: true }, events: &[] };
    let next = PriorBoundary { source: BoundarySource { queried_to: 39, scope_valid: true }, events: &[] };
    let lost = boundary_replacement(Some(prior), Some(next));
    assert(lost == Err(MetricsError::Unavailable)); // checks boundary_replacement_rule as bucket_publication_boundary with allocation_bucket_publication_client::refuses_a_backward_boundary_cut in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let absent = boundary_replacement(None, None);
    assert(absent == Ok(()));
}

fn identical_boundary_payloads_must_have_the_same_events() {
    let event = BoundaryEvent {
        revision: 5, kind: UsageEventKind::Checkpoint, started_at: 10, ended_at: 20,
        allocation: Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 2 },
    };
    let left = [event];
    let matched = same_boundary_events(&left, &left);
    assert(matched); // checks same_boundary_events_rule as bucket_publication_boundary_events with allocation_bucket_publication_client::identical_boundary_payloads_must_have_the_same_events in allocation_bucket_coverage::publication_preserves_legacy_version_and_source_fences
    let missing = same_boundary_events(&left, &[]);
    assert(!missing);
}

fn materialization_refuses_an_event_after_the_observed_head() {
    let zero = UsageTotals { uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0 };
    let allocation = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 0 };
    let live = SandboxUsage {
        sandbox_id: SandboxId(String::new()), owner: SubjectId(String::new()),
        name: String::new(), status: String::new(), allocation: allocation.clone(),
        created_at: 1, tracking_started_at: 1, last_observed_at: 20,
        source_seq: 5, source_revision: 1, revision: 5, has_started: true, complete_lifecycle: true,
        totals: zero.clone(),
    };
    let event = UsageEvent {
        sandbox_id: SandboxId(String::new()), owner: SubjectId(String::new()),
        revision: 6, source_seq: 6, kind: UsageEventKind::Checkpoint,
        started_at: 10, ended_at: 20, status: String::new(),
        allocation: allocation.clone(), next_allocation: allocation, quantity: zero,
    };
    let rejected = validate_materialization_events(&live, &[event]);
    assert(rejected == Err(MetricsError::Unavailable)); // checks materialization_events_rule as bucket_publication_materialize_events with allocation_bucket_publication_client::materialization_refuses_an_event_after_the_observed_head in allocation_bucket_coverage::boundary_capture_and_validation_preserve_revision_evidence
    let no_events = validate_materialization_events(&live, &[]);
    assert(no_events == Ok(()));
}

fn renders_the_exact_day_key_and_keeps_delimiters() {
    let normal = allocation_bucket_key("sandbox:a", 86_400);
    proof {
        reveal_strlit("sandbox:a");
        reveal_strlit("sandbox:a:86400");
        reveal_with_fuel(bucket_day_digits, 7);
    }
    assert(normal@ =~= "sandbox:a:86400"@);
    let zero = allocation_bucket_key("", 0);
    proof { reveal_strlit(""); reveal_strlit(":0"); reveal_with_fuel(bucket_day_digits, 2); }
    assert(zero@ =~= ":0"@); // checks allocation_bucket_key_rule as bucket_publication_key with allocation_bucket_publication_client::renders_the_exact_day_key_and_keeps_delimiters in allocation_bucket_coverage::retained_summary_checks_bson_width_and_exact_byte_binding
}


fn publication_requires_both_unchanged_digests() {
    let comparable = PublicationPlan::SameRevision { compare_summary: true };
    let stored = PublicationDigests { content: Some("summary"), revision_evidence: Some("revision") };
    let other = PublicationDigests { content: Some("summary"), revision_evidence: Some("changed") };
    let missing = PublicationDigests { content: Some("summary"), revision_evidence: None };
    let other_content = PublicationDigests { content: Some("changed"), revision_evidence: Some("revision") };
    let changed = check_publication_digests(StoredProjectionVersion::Int32(3), &comparable, Some(stored), Some(other));
    let removed = check_publication_digests(StoredProjectionVersion::Int32(3), &comparable, Some(stored), Some(missing));
    assert(changed is Refuse && removed is Refuse); // checks publication_digest_rule as bucket_publication_digest_fence with allocation_bucket_publication_client::publication_requires_both_unchanged_digests in allocation_bucket_coverage::publication_preserves_equal_coverage_digest_fence
    let replaced_content = check_publication_digests(StoredProjectionVersion::Int32(3), &comparable, Some(stored), Some(other_content));
    let exact = check_publication_digests(StoredProjectionVersion::Other, &comparable, Some(stored), Some(stored));
    let absent = check_publication_digests(StoredProjectionVersion::Other, &comparable, Some(missing), Some(missing));
    let legacy = check_publication_digests(StoredProjectionVersion::Int32(2), &comparable, Some(stored), Some(other));
    let no_version = check_publication_digests(StoredProjectionVersion::Missing, &comparable, Some(stored), Some(other));
    let changed_coverage = check_publication_digests(
        StoredProjectionVersion::Int32(3), &PublicationPlan::SameRevision { compare_summary: false },
        Some(stored), Some(other),
    );
    let wrong_type = check_publication_digests(StoredProjectionVersion::Other, &comparable, Some(stored), None);
    assert(replaced_content is Refuse && exact is Allow && absent is Allow);
    assert(legacy is Allow && no_version is Allow && changed_coverage is Allow);
    assert(wrong_type is CompareBson);
}

fn publication_distinguishes_missing_from_empty_digest() {
    let same = same_digest(Some("revision"), Some("revision"));
    let changed = same_digest(Some("revision"), Some("changed"));
    let absent = same_digest(None, None);
    let empty = same_digest(None, Some(""));
    assert(same && !changed && absent && !empty); // checks optional_digest_equality as bucket_publication_optional_digest with allocation_bucket_publication_client::publication_distinguishes_missing_from_empty_digest in allocation_bucket_coverage::publication_preserves_equal_coverage_digest_fence
}

}
