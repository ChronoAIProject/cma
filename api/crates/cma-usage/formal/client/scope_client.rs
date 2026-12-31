use cma_usage::sandbox_metrics::measured_evidence::batch::BatchError;
use cma_usage::measured_batch_proofs::*;
use vstd::prelude::*;

verus! {

fn scope(from_ms: u64, to_ms: u64) -> (r: ScopeInput<'static>)
    ensures r.owner@ == b"owner"@, r.sandbox@ == b"sandbox"@, r.window@ == b"window"@,
        r.rate_card@ == b"rate"@, r.rate_version == 1,
        r.from_ms == from_ms, r.to_ms == to_ms,
{
    ScopeInput {
        owner: b"owner", sandbox: b"sandbox", window: b"window", rate_card: b"rate",
        rate_version: 1, from_ms, to_ms,
    }
}

fn admits_exactly_fifteen_minutes_with_aligned_bounds() {
    let exact = validate_scope(scope(0, 900_000));
    assert(exact == Ok(())); // checks scope_admission_rule as measured_batch_scope with scope_client::admits_exactly_fifteen_minutes_with_aligned_bounds in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
    let wide = validate_scope(scope(0, 901_000));
    let uneven = validate_scope(scope(1, 900_000));
    assert(wide == Err(BatchError::Invalid) && uneven == Err(BatchError::Invalid));
}

fn requires_the_complete_stored_reference() {
    let saved = EvidenceIdentity { id: "sample", digest: "a" };
    let same = same_reference(saved, saved);
    let other = same_reference(saved, EvidenceIdentity { id: "sample", digest: "b" });
    assert(same && !other); // checks same_reference_rule as measured_batch_reference with scope_client::requires_the_complete_stored_reference in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn rejects_revision_overflow_after_the_last_revision() {
    let initial = correction_revision(None);
    let next = correction_revision(Some(7));
    let overflow = correction_revision(Some(u64::MAX));
    assert(initial == Ok(1) && next == Ok(8) && overflow == Err(BatchError::Conflict)); // checks correction_revision_rule as measured_batch_revision with scope_client::rejects_revision_overflow_after_the_last_revision in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn binds_the_payload_revision_to_predecessor_presence() {
    let stored = EvidenceIdentity { id: "sample", digest: "a" };
    let valid = validate_header((1, 1, 1), 2, Some(stored), 900_000, 900_000);
    let absent = validate_header((1, 1, 1), 2, None, 900_000, 900_000);
    assert(valid == Ok(()) && absent == Err(BatchError::Invalid)); // checks header_rule as measured_batch_header with scope_client::binds_the_payload_revision_to_predecessor_presence in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
    let legacy = validate_header((2, 1, 1), 2, Some(stored), 900_000, 900_000);
    let short = validate_header((1, 1, 1), 2, Some(stored), 899_999, 900_000);
    assert(legacy == Err(BatchError::Invalid) && short == Err(BatchError::Invalid));
}

fn includes_the_requested_rate_version_in_scope_identity() {
    let original = scope(0, 60_000);
    let changed = ScopeInput { rate_version: 2, ..original };
    let same = same_scope(original, original);
    let differs = same_scope(original, changed);
    assert(same && !differs); // checks scope_identity_rule as measured_batch_identity with scope_client::includes_the_requested_rate_version_in_scope_identity in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn refuses_a_correction_that_moves_the_cutoff_back() {
    let original = scope(0, 60_000);
    let same = admit_correction(original, original, 60_000, 60_000, 1);
    let back = admit_correction(original, original, 59_999, 60_000, 1);
    assert(same == Ok(2) && back == Err(BatchError::Conflict)); // checks correction_fence_rule as measured_batch_correction with scope_client::refuses_a_correction_that_moves_the_cutoff_back in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn accepts_only_the_exact_successor() {
    let original = scope(0, 60_000);
    let prior = EvidenceIdentity { id: "previous", digest: "a" };
    let valid = validate_successor_fence(original, original, 60_000, 60_000, 2, 1, Some(prior), prior);
    let skip = validate_successor_fence(original, original, 60_000, 60_000, 3, 1, Some(prior), prior);
    let replacement = EvidenceIdentity { id: "changed", ..prior };
    let other = validate_successor_fence(original, original, 60_000, 60_000, 2, 1, Some(replacement), prior);
    assert(valid == Ok(()) && skip == Err(BatchError::Conflict) && other == Err(BatchError::Conflict)); // checks successor_fence_rule as measured_batch_successor with scope_client::accepts_only_the_exact_successor in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn matches_the_requested_correction_and_cutoff() {
    let original = scope(0, 60_000);
    let prior = EvidenceIdentity { id: "previous", digest: "a" };
    let same = matches_frozen_request(original, original, 60_000, 60_000, Some(prior), Some(prior));
    let other = matches_frozen_request(original, original, 60_000, 60_001, Some(prior), Some(prior));
    assert(same && !other); // checks request_match_rule as measured_batch_replay with scope_client::matches_the_requested_correction_and_cutoff in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
    let missing = matches_frozen_request(original, original, 60_000, 60_000, Some(prior), None);
    assert(!missing);
}

fn preserves_the_exact_canonical_bytes() {
    let same = same_bytes(b"contents", b"contents");
    let trailing = same_bytes(b"contents", b"contents ");
    assert(same && !trailing); // checks same_bytes_rule as measured_batch_bytes with scope_client::preserves_the_exact_canonical_bytes in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn admits_the_last_interval() {
    let exact = require_interval_limit(12_288);
    let above = require_interval_limit(12_289);
    assert(exact == Ok(()) && above == Err(BatchError::Invalid)); // checks interval_limit_rule as measured_batch_interval_limit with scope_client::admits_the_last_interval in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn caps_the_sum_across_all_metrics() {
    let exact = require_metric_sizes([4_096, 4_096, 4_096]);
    let above = require_metric_sizes([4_096, 4_096, 4_097]);
    assert(exact == Ok(()) && above == Err(BatchError::Invalid)); // checks metric_size_rule as measured_batch_metric_size with scope_client::caps_the_sum_across_all_metrics in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn requires_both_interval_edges() {
    let exact = validate_interval_edges(Some(0), Some(60_000), 0, 60_000);
    let outside = validate_interval_edges(Some(0), Some(60_001), 0, 60_000);
    assert(exact == Ok(()) && outside == Err(BatchError::Invalid)); // checks interval_edges_rule as measured_batch_interval_edges with scope_client::requires_both_interval_edges in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn requires_every_digest() {
    let exact = require_digest_count(2, 2);
    let missing = require_digest_count(2, 1);
    assert(exact == Ok(()) && missing == Err(BatchError::Invalid)); // checks digest_count_rule as measured_batch_digest_count with scope_client::requires_every_digest in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn keeps_canonical_unsigned_digits() {
    let zero_text = [48u8];
    let leading_text = [48u8, 49];
    let sign_text = [45u8, 49];
    let zero = canonical_decimal(&zero_text);
    let leading = canonical_decimal(&leading_text);
    let sign = canonical_decimal(&sign_text);
    assert(zero && !leading && !sign); // checks decimal_encoding_rule as measured_batch_decimal with scope_client::keeps_canonical_unsigned_digits in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}


fn rejects_uppercase_digest_digits_and_wrong_width(lowercase: &[u8], uppercase: &[u8], shorter: &[u8])
    requires
        lowercase@.len() == 64,
        forall |i: int| 0 <= i < 64 ==> #[trigger] lowercase@[i] == 97,
        uppercase@.len() == 64, uppercase@[0] == 65,
        shorter@.len() == 63,
{
    let allowed = digest_text(lowercase);
    let refused_upper = digest_text(uppercase);
    let refused_short = digest_text(shorter);
    assert(allowed && !refused_upper && !refused_short); // checks digest_text_rule as measured_batch_digest_text with scope_client::rejects_uppercase_digest_digits_and_wrong_width in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn only_unmapped_can_omit_allocation() {
    let missing = allocation_input(None, None, false, IntervalStatus::Unmapped);
    let pending = allocation_input(None, None, false, IntervalStatus::Pending);
    let digest = [48u8; 64];
    let supplied = allocation_input(Some(6), Some(&digest), true, IntervalStatus::Pending);
    assert(missing is Missing && pending is Refuse && supplied is Parse); // checks allocation_input_rule as measured_batch_allocation_input with scope_client::only_unmapped_can_omit_allocation in sandbox_metrics::measured_evidence::coverage::tests::coverage_preserves_exact_clipping_pause_and_unmounted_volume_pending
}

fn estimated_coverage_needs_the_same_full_observation_shape() {
    let input = IntervalShapeInput {
        status: IntervalStatus::Estimated, duration: 60_000, expected: 60_000,
        metric: MetricKind::Cpu, allocation_valid: true, observed_quantity: true,
        physical_series: true, references: 2, derived: true,
    };
    let complete = interval_shape(input);
    let insufficient = interval_shape(IntervalShapeInput {
        status: IntervalStatus::Estimated, duration: 60_000, expected: 60_000,
        metric: MetricKind::Cpu, allocation_valid: true, observed_quantity: true,
        physical_series: true, references: 1, derived: true,
    });
    assert(complete is CompareEstimated && insufficient is Refuse); // checks interval_shape_rule as measured_batch_interval_shape with scope_client::estimated_coverage_needs_the_same_full_observation_shape in sandbox_metrics::measured_evidence::coverage::tests::late_interior_gap_interpolation_is_exact_bounded_and_capped
}

fn requires_a_positive_interval_duration() {
    let normal = positive_interval(30, 60);
    let empty = positive_interval(60, 60);
    assert(normal == Some(30) && empty.is_none()); // checks positive_interval_rule as measured_batch_duration with scope_client::requires_a_positive_interval_duration in sandbox_metrics::measured_evidence::coverage::tests::coverage_preserves_exact_clipping_pause_and_unmounted_volume_pending
}

fn requires_present_allocation_to_decode() {
    let valid = complete_allocation(Some(7), true, 30, 30);
    let missing = complete_allocation(Some(7), false, 30, 30);
    let long = complete_allocation(Some(7), true, 31, 30);
    assert(valid && !missing && !long); // checks complete_allocation_rule as measured_batch_allocation_complete with scope_client::requires_present_allocation_to_decode in sandbox_metrics::measured_evidence::coverage::tests::coverage_preserves_exact_clipping_pause_and_unmounted_volume_pending
}

fn cpu_and_volume_use_different_units() {
    let cpu = measured_unit(MetricKind::Cpu);
    let volume = measured_unit(MetricKind::VolumeUsed);
    assert(cpu@ == "core_seconds"@ && volume@ == "byte_milliseconds"@); // checks measured_unit_rule as measured_batch_unit with scope_client::cpu_and_volume_use_different_units in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn the_volume_kinds_stay_distinct() {
    let equal = matching_metric(MetricKind::VolumeCapacity, MetricKind::VolumeCapacity);
    let wrong = matching_metric(MetricKind::VolumeCapacity, MetricKind::VolumeUsed);
    assert(equal && !wrong); // checks same_metric_rule as measured_batch_metric_identity with scope_client::the_volume_kinds_stay_distinct in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn memory_is_not_a_retained_volume() {
    let volume = volume_metric(MetricKind::VolumeUsed);
    let memory = volume_metric(MetricKind::Memory);
    assert(volume && !memory); // checks volume_metric_rule as measured_batch_volume_kind with scope_client::memory_is_not_a_retained_volume in sandbox_metrics::measured_evidence::coverage::tests::coverage_preserves_exact_clipping_pause_and_unmounted_volume_pending
}

fn accepts_only_the_original_retained_text() {
    let record = bind_retained_text(Some("retained"), "retained");
    let other = bind_retained_text(Some("another"), "retained");
    let missing = bind_retained_text(None, "retained");
    assert(record == Ok(()) && other == Err(BatchError::Invalid) && missing == Err(BatchError::Invalid)); // checks text_binding_rule as measured_batch_text_binding with scope_client::accepts_only_the_original_retained_text in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn rejects_an_internal_gap() {
    let exact = adjacent_intervals(60_000, 60_000);
    let gap = adjacent_intervals(60_000, 60_001);
    assert(exact == Ok(()) && gap == Err(BatchError::Invalid)); // checks retained_boundary_rule as measured_batch_interval_adjacent with scope_client::rejects_an_internal_gap in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn unsigned_magnitude_compares_width_then_octets(order_witness: &[u8])
    requires order_witness@ == seq![1u8, 20u8],
{
    let narrow = [255u8];
    let wide = [1u8, 0u8];
    let below = magnitude_at_most(&narrow, &wide);
    let above = magnitude_at_most(order_witness, &wide);
    assert(below && !above); // checks magnitude_order_rule as measured_batch_magnitude_order with scope_client::unsigned_magnitude_compares_width_then_octets in sandbox_metrics::measured_evidence::coverage::tests::late_interior_gap_interpolation_is_exact_bounded_and_capped
    let exact = magnitude_at_most(&wide, &wide);
    assert(exact);
}

fn estimated_has_an_independent_coverage_slot() {
    let slot = coverage_slot(IntervalStatus::Estimated);
    let measured = coverage_slot(IntervalStatus::Measured);
    assert(slot == 2 && measured == 1); // checks coverage_slot_rule as measured_batch_coverage_slot with scope_client::estimated_has_an_independent_coverage_slot in sandbox_metrics::measured_evidence::coverage::tests::late_interior_gap_interpolation_is_exact_bounded_and_capped
}

fn every_count_must_match() {
    let prior = [3u64, 3, 0, 2, 1, 0, 0];
    let changed = [3u64, 3, 0, 2, 0, 0, 0];
    let same = identical_coverage(prior, prior);
    let differs = identical_coverage(prior, changed);
    assert(same && !differs); // checks coverage_value_rule as measured_batch_coverage_match with scope_client::every_count_must_match in sandbox_metrics::measured_evidence::coverage::tests::coverage_preserves_exact_clipping_pause_and_unmounted_volume_pending
}

fn adds_expected_and_status_durations_separately() {
    let prior = [30u64, 15, 0, 10, 5, 0, 0];
    let added = coverage_step(&prior, 10, 20, 30, IntervalStatus::Estimated);
    assert(added.expected == Some(40) && added.duration == Some(10) && added.slot == 2); // checks coverage_step_rule as measured_batch_coverage_step with scope_client::adds_expected_and_status_durations_separately in sandbox_metrics::measured_evidence::coverage::tests::late_interior_gap_interpolation_is_exact_bounded_and_capped
    let reversed = coverage_step(&prior, 0, 30, 20, IntervalStatus::Estimated);
    assert(reversed.duration.is_none());
}

fn takes_the_latest_source_sequence_from_its_revision() {
    let retained = watermark_coordinates(Some(1), Some((6, 8)));
    let missing = watermark_coordinates(Some(1), None);
    assert((retained matches Some(row) && row.first == 1 && row.last == 6 && row.source_seq == 8) && missing.is_none()); // checks watermark_coordinates_rule as measured_batch_watermark with scope_client::takes_the_latest_source_sequence_from_its_revision in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn changed_sequence_changes_the_watermark() {
    let original = FrozenHistory { first: 1, last: 6, last_seq: 8, hash: "a" };
    let duplicate = same_allocation_history(Some(FrozenHistory { first: 1, last: 6, last_seq: 8, hash: "a" }), Some(original));
    let changed = same_allocation_history(Some(FrozenHistory { first: 1, last: 6, last_seq: 9, hash: "a" }),
        Some(FrozenHistory { first: 1, last: 6, last_seq: 8, hash: "a" }));
    assert(duplicate && !changed); // checks same_allocation_history_rule as measured_batch_history with scope_client::changed_sequence_changes_the_watermark in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}


fn keeps_the_exact_stream_namespace_and_coordinates() {
    let identity = stream_identity("owner", "sandbox", 1_000, 2_000);
    assert(identity.namespace@ == "measured-evidence-stream-v1"@ && identity.owner@ == "owner"@ && identity.sandbox@ == "sandbox"@ && identity.from == 1_000 && identity.to == 2_000); // checks stream_identity_rule as measured_batch_stream_identity with scope_client::keeps_the_exact_stream_namespace_and_coordinates in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn retains_the_original_revision_in_the_evidence_namespace() {
    let identity = evidence_namespace("original", 7);
    assert(identity.0@ == "measured-evidence-v1"@ && identity.1@ == "original"@ && identity.2 == 7); // checks evidence_namespace_rule as measured_batch_evidence_namespace with scope_client::retains_the_original_revision_in_the_evidence_namespace in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn keeps_cpu_memory_then_retained_volume() {
    let selected = billed_metrics();
    assert(selected@[0] is Cpu && selected@[1] is Memory && selected@[2] is VolumeUsed); // checks billed_metrics_rule as measured_batch_metrics with scope_client::keeps_cpu_memory_then_retained_volume in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

fn refuses_only_an_unchanged_correction() {
    let before = [1u8, 2];
    let changed = [1u8, 3];
    let same = require_correction_change(&before, &before, None, None);
    let revised = require_correction_change(&before, &changed, None, None);
    assert(same == Err(BatchError::Conflict) && revised == Ok(())); // checks correction_has_change_rule as measured_batch_change with scope_client::refuses_only_an_unchanged_correction in sandbox_metrics::measured_evidence::coverage::tests::frozen_batches_replay_stably_and_bind_corrections_to_original_scope
}

}
