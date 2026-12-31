use cma_usage::{
    completeness_publication_rules::CompletenessBindings,
    measured_completeness_rules::{MeasuredManifestScope, MeasuredRebuildScope},
    measured_replay_rules::{
        measured_bindings_invalidated, measured_refresh_metric, measured_refresh_stage, measured_replay_decimal, measured_replay_scope,
        replay_binding_relevant, replay_binding_revokes, replay_covers, replay_range_contains, replay_ranges_contain,
        replay_first_segment, replay_same_assignment, replay_sample_key, replay_support_successor,
        MeasuredReplayWitness, MeasuredReplayAssignment, MeasuredReplaySegment, MeasuredReplayBinding, MeasuredRefreshStage,
        replay_physical_point, replay_physical_ranges, replay_physical_row_covered,
        replay_has_sample_successor, replay_observation_covered, replay_retains_physical,
        replay_retains_samples, replay_sample_point, replay_sample_ranges, replay_sample_row_covered,
        replay_sample_span_covered, replay_sample_successor, replay_support_successor_rule,
        measured_replay_metric_passes, measured_replay_metrics, measured_replay_metrics_rule, measured_replay_decimal_rule,
        measured_replay_probe, measured_replay_probe_rule, MeasuredRefreshMetric,
        MeasuredReplayMetricFailure, MeasuredReplayMetricInput,
        MeasuredPhysicalSupport, MeasuredRetainedSample, MeasuredSampleSpan,
        MeasuredReplayManifest, MeasuredReplayTarget,
    },
    sandbox_metrics::Range,
    usage_outbox_rules::decimal_prefix,
};
use vstd::prelude::*;

verus! {

pub fn prior_evidence_precedes_availability_and_the_replacement_is_exact() {
    let initial = measured_refresh_stage(None::<u8>, None::<u8>, false, None::<u8>);
    let missing_both = measured_refresh_stage(Some(1u8), None::<u8>, false, None::<u8>);
    let unavailable = measured_refresh_stage(Some(1u8), Some(2u8), false, None::<u8>);
    let missing_replacement = measured_refresh_stage(Some(1u8), Some(2u8), true, None::<u8>);
    let compare = measured_refresh_stage(Some(1u8), Some(2u8), true, Some(3u8));
    assert(initial is Initial && missing_both is Corrupt && unavailable is Unavailable // checks measured_refresh_stage_rule as measured_refresh_stage with measured_replay_rules::prior_evidence_precedes_availability_and_the_replacement_is_exact in measured_replay_boundary::refresh_first_checks_for_prior_evidence_then_source
        && missing_replacement is Corrupt
        && (compare matches MeasuredRefreshStage::Compare { previous: 2u8, frozen: 3u8 }));
}

pub fn replay_requires_the_original_issuer_sandbox_and_fact_minute() {
    proof { reveal_strlit("issuer"); reveal_strlit("sandbox"); reveal_strlit("other"); }
    let mut manifest = MeasuredReplayManifest {
        scope: MeasuredManifestScope {
            version: 1, hold: None, minute: 60,
            stream: "stream", source: "source", epoch: "epoch", owner: "owner", namespace: "namespace",
            resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
        },
        fact_minute: 60, issuer: "issuer", sandbox: "sandbox",
    };
    let target = MeasuredReplayTarget {
        scope: MeasuredRebuildScope {
            minute: 60, stream: "stream", source: "source", epoch: "epoch", owner: "owner", namespace: "namespace",
            resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
        },
        issuer: "issuer", sandbox: "sandbox",
    };
    let matches = measured_replay_scope(&manifest, &target);
    manifest.issuer = "other";
    let wrong_issuer = measured_replay_scope(&manifest, &target);
    manifest.issuer = "issuer";
    manifest.sandbox = "other";
    let wrong_sandbox = measured_replay_scope(&manifest, &target);
    manifest.sandbox = "sandbox";
    manifest.fact_minute = 120;
    let wrong_minute = measured_replay_scope(&manifest, &target);
    assert(matches && !wrong_issuer && !wrong_sandbox && !wrong_minute); // checks measured_replay_scope_rule as measured_replay_scope with measured_replay_rules::replay_requires_the_original_issuer_sandbox_and_fact_minute in measured_replay_boundary::retained_identity_rejects_foreign_issuer_sandbox_and_fact_minute
}

pub fn refresh_coverage_loss_requires_invalidation_before_support() {
    let lost = measured_refresh_metric(3, 2, None, None);
    let unseen = measured_refresh_metric(3, 3, None, Some("0"));
    let withdrawn = measured_refresh_metric(3, 4, Some("0"), None);
    let supported = measured_refresh_metric(u128::MAX, u128::MAX, Some("0"), Some("0"));
    assert(lost is RequireInvalidation && unseen is Retained && withdrawn is RequireInvalidation && supported is CheckSupport); // checks measured_refresh_metric_rule as measured_refresh_metric with measured_replay_rules::refresh_coverage_loss_requires_invalidation_before_support in measured_replay_boundary::refresh_loss_and_preserved_coverage_select_the_original_work
}


fn binding(id: &str, revision: u64, verified: bool) -> (result: MeasuredReplayBinding<'_>)
    ensures result.id == id, result.revision == revision, result.verified == verified,
        result.physical_key@ == "physical"@, result.home,
        result.sandbox@ == "sandbox"@, result.owner@ == "owner"@,
{
    MeasuredReplayBinding {
        id, revision, physical_key: "physical".to_string(), sandbox: "sandbox",
        owner: "owner", home: true, verified,
    }
}

pub fn relevance_requires_the_same_owner_and_dimension() {
    proof { reveal_strlit("owner"); reveal_strlit("foreign"); }
    let home = binding("a", 7, true);
    let matches = replay_binding_relevant(&home, "sandbox", "owner", 2);
    let wrong_owner = replay_binding_relevant(&home, "sandbox", "foreign", 2);
    let wrong_dimension = replay_binding_relevant(&home, "sandbox", "owner", 1);
    assert(matches && !wrong_owner && !wrong_dimension); // checks replay_binding_relevant_rule as replay_binding_relevant with measured_replay_rules::relevance_requires_the_same_owner_and_dimension in measured_replay_boundary::replay_binding_requires_the_same_owner_and_dimension
}

pub fn revocation_requires_a_strictly_newer_fenced_row() {
    proof { reveal_strlit("physical"); reveal_strlit("other"); }
    let old = binding("a", 7, true);
    let equal = binding("a", 7, false);
    let mut newer = binding("a", 8, false);
    let revoked = replay_binding_revokes(&old, &newer);
    let same_revision = replay_binding_revokes(&old, &equal);
    newer.physical_key = "other".to_string();
    let wrong_physical_key = replay_binding_revokes(&old, &newer);
    assert(revoked && !same_revision && !wrong_physical_key); // checks replay_binding_revokes_rule as replay_binding_revokes with measured_replay_rules::revocation_requires_a_strictly_newer_fenced_row in measured_replay_boundary::replay_revocation_requires_a_strictly_newer_fenced_row
}

pub fn no_binding_is_invalidated_by_absence() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let previous = [binding("a", 7, true), binding("b", 3, true)];
    let partial = [binding("a", 8, false)];
    let complete = [binding("a", 8, false), binding("b", 4, false)];
    let empty = measured_bindings_invalidated(&[], &complete, "sandbox", "owner", 2);
    let partial = measured_bindings_invalidated(&previous, &partial, "sandbox", "owner", 2);
    let complete = measured_bindings_invalidated(&previous, &complete, "sandbox", "owner", 2);
    assert(!empty && !partial && complete); // checks measured_bindings_invalidated_rule as measured_bindings_invalidated with measured_replay_rules::no_binding_is_invalidated_by_absence in measured_replay_boundary::replay_requires_a_revocation_for_each_relevant_binding
}


pub fn adjacent_ranges_cover_but_a_later_start_leaves_a_gap() {
    let target = Range { from: 10, to: 12 };
    let adjacent = [Range { from: 10, to: 11 }, Range { from: 11, to: 12 }];
    let late = [Range { from: 11, to: 12 }];
    let covered = replay_covers(target, &adjacent);
    let starts_late = replay_covers(target, &late);
    proof {
        assert(adjacent@.len() == 2 && late@.len() == 1);
        assert forall |point: int| 10 <= point < 12 implies
            #[trigger] replay_ranges_contain(adjacent@, 2, point) by {
            if point == 10 {
                assert(replay_range_contains(adjacent@[0], point));
            } else {
                assert(replay_range_contains(adjacent@[1], point));
            }
        }
        assert forall |i: int| 0 <= i < 1 implies !replay_range_contains(#[trigger] late@[i], 10) by {
            assert(i == 0);
        }
        assert(!replay_ranges_contain(late@, 1, 10));
    }
    assert(covered && !starts_late); // checks replay_covers_rule as replay_covers with measured_replay_rules::adjacent_ranges_cover_but_a_later_start_leaves_a_gap in measured_replay_boundary::binding_ranges_must_cover_every_original_second
}


pub fn assignment_requires_the_original_runtime_generation() {
    let previous = MeasuredReplayAssignment {
        binding: binding("a", 7, true), deployment: "deployment", native_sandbox_uid: "sandbox-uid",
        pod_name: Some("pod"), pod_uid: Some("pod-uid"), volume_name: "volume", volume_uid: "volume-uid",
        claim_uid: "claim-uid", runtime_container_id: Some("container"),
        restart_count: Some(1), runtime_generation: Some(4),
    };
    let mut candidate = MeasuredReplayAssignment {
        binding: binding("a", 8, true), deployment: "deployment", native_sandbox_uid: "sandbox-uid",
        pod_name: Some("pod"), pod_uid: Some("pod-uid"), volume_name: "volume", volume_uid: "volume-uid",
        claim_uid: "claim-uid", runtime_container_id: Some("container"),
        restart_count: Some(1), runtime_generation: Some(4),
    };
    let same = replay_same_assignment(&previous, &candidate);
    candidate.runtime_generation = Some(5);
    let replacement_generation = replay_same_assignment(&previous, &candidate);
    candidate.runtime_generation = Some(4);
    candidate.binding.revision = 6;
    let older = replay_same_assignment(&previous, &candidate);
    assert(same && !replacement_generation && !older); // checks replay_same_assignment_rule as replay_same_assignment with measured_replay_rules::assignment_requires_the_original_runtime_generation in measured_replay_boundary::candidate_must_retain_the_assigned_incarnation
}


pub fn signed_zero_coordinates_coincide_without_rounding_adjacent_values() {
    let negative_subnormal = replay_sample_key(0x8000_0000_0000_0001);
    let negative_zero = replay_sample_key(0x8000_0000_0000_0000);
    let positive_zero = replay_sample_key(0);
    let positive_subnormal = replay_sample_key(1);
    let one = replay_sample_key(0x3ff0_0000_0000_0000);
    let after_one = replay_sample_key(0x3ff0_0000_0000_0001);
    assert(negative_subnormal < negative_zero && negative_zero == positive_zero // checks replay_sample_key_rule as replay_sample_key with measured_replay_rules::signed_zero_coordinates_coincide_without_rounding_adjacent_values in measured_replay_boundary::sample_endpoint_keys_keep_fractional_gaps_and_signed_zero
        && positive_zero < positive_subnormal && one + 1 == after_one);
}

pub fn first_retained_segment_is_used_for_a_repeated_binding_id() {
    proof { reveal_strlit("first"); reveal_strlit("retained"); reveal_strlit("missing"); }
    let segments = [
        MeasuredReplaySegment { id: "first", value: 2u8 },
        MeasuredReplaySegment { id: "retained", value: 11u8 },
        MeasuredReplaySegment { id: "retained", value: 22u8 },
    ];
    let retained = replay_first_segment(&segments, "retained");
    let missing = replay_first_segment(&segments, "missing");
    assert((retained matches Some(row) && *row == 11) && missing.is_none()); // checks replay_first_segment_rule as replay_first_segment with measured_replay_rules::first_retained_segment_is_used_for_a_repeated_binding_id in measured_replay_boundary::first_retained_segment_wins_on_duplicate_binding_ids
}

pub fn a_successor_must_keep_the_original_segment_and_witness() {
    proof { reveal_strlit("retained"); reveal_strlit("foreign"); reveal_strlit("candidate"); }
    let previous = MeasuredReplayAssignment {
        binding: binding("old", 7, true), deployment: "deployment", native_sandbox_uid: "sandbox-uid",
        pod_name: Some("pod"), pod_uid: Some("pod-uid"), volume_name: "volume", volume_uid: "volume-uid",
        claim_uid: "claim-uid", runtime_container_id: Some("container"),
        restart_count: Some(1), runtime_generation: Some(4),
    };
    let mut candidate = MeasuredReplayAssignment {
        binding: binding("candidate", 8, true), deployment: "deployment", native_sandbox_uid: "sandbox-uid",
        pod_name: Some("pod"), pod_uid: Some("pod-uid"), volume_name: "volume", volume_uid: "volume-uid",
        claim_uid: "claim-uid", runtime_container_id: Some("container"),
        restart_count: Some(1), runtime_generation: Some(4),
    };
    let physical = replay_support_successor("retained", &previous, "retained", &candidate, MeasuredReplayWitness::Physical);
    let wrong_segment = replay_support_successor("retained", &previous, "foreign", &candidate, MeasuredReplayWitness::Physical);
    candidate.binding.verified = false;
    let unverified = replay_support_successor("retained", &previous, "retained", &candidate, MeasuredReplayWitness::Physical);
    let observed = replay_support_successor("retained", &previous, "retained", &candidate, MeasuredReplayWitness::Observation("candidate"));
    let wrong_observation = replay_support_successor("retained", &previous, "retained", &candidate, MeasuredReplayWitness::Observation("foreign"));
    assert(physical && !wrong_segment && !unverified && observed && !wrong_observation); // checks replay_support_successor_rule as replay_support_successor with measured_replay_rules::a_successor_must_keep_the_original_segment_and_witness in measured_replay_boundary::successor_checks_the_original_id_and_the_matching_proof_source
}


pub fn coverage_decimals_keep_plus_and_padding() {
    let padded = [b'+', b'0', b'4', b'2'];
    let bare_plus = [b'+'];
    let negative = [b'-', b'0'];
    let amount = measured_replay_decimal(&padded);
    let missing = measured_replay_decimal(&bare_plus);
    let signed = measured_replay_decimal(&negative);
    proof {
        assert(padded@.subrange(1, 4) =~= seq![b'0', b'4', b'2']);
        reveal_with_fuel(decimal_prefix, 4);
        assert(decimal_prefix(seq![b'0', b'4', b'2']) == 42);
    }
    assert(amount == Some(42) && missing.is_none() && signed.is_none()); // checks measured_replay_decimal_rule as measured_replay_decimal with measured_replay_rules::coverage_decimals_keep_plus_and_padding in measured_replay_boundary::coverage_decimal_matches_the_existing_unsigned_parser
}


fn physical(original_id: &str, revision: u64, verified: bool) -> (row: MeasuredPhysicalSupport<'_>)
    ensures
        row.original_id == original_id,
        row.range.from == 10, row.range.to == 11,
        row.assignment.binding.id@ == "binding"@,
        row.assignment.binding.revision == revision, row.assignment.binding.verified == verified,
        row.assignment.binding.physical_key@ == "physical"@, row.assignment.binding.home,
        row.assignment.binding.sandbox@ == "sandbox"@, row.assignment.binding.owner@ == "owner"@,
        row.assignment.deployment@ == "deployment"@, row.assignment.native_sandbox_uid@ == "sandbox-uid"@,
        row.assignment.pod_name == None, row.assignment.pod_uid == None,
        row.assignment.volume_name@ == "volume"@, row.assignment.volume_uid@ == "volume-uid"@,
        row.assignment.claim_uid@ == "claim"@, row.assignment.runtime_container_id == None,
        row.assignment.restart_count == None, row.assignment.runtime_generation == None,
{
    MeasuredPhysicalSupport {
        original_id,
        assignment: MeasuredReplayAssignment {
            binding: binding("binding", revision, verified),
            deployment: "deployment", native_sandbox_uid: "sandbox-uid",
            pod_name: None, pod_uid: None, volume_name: "volume", volume_uid: "volume-uid",
            claim_uid: "claim", runtime_container_id: None, restart_count: None, runtime_generation: None,
        },
        range: Range { from: 10, to: 11 },
    }
}

pub fn equal_intervals_only_count_for_the_original_segment() {
    proof { reveal_strlit("same"); reveal_strlit("foreign"); }
    let old = physical("same", 7, true);
    let matching = [physical("same", 8, true)];
    let foreign = [physical("foreign", 8, true)];
    let good = replay_physical_ranges(&old, &matching);
    let wrong = replay_physical_ranges(&old, &foreign);
    proof {
        assert(replay_support_successor_rule(old.original_id, &old.assignment, matching@[0].original_id,
            &matching@[0].assignment, MeasuredReplayWitness::Physical, true));
        assert(replay_range_contains(matching@[0].range, 10));
        assert(replay_physical_point(&old, matching@, 10));
        assert forall |i: int| 0 <= i < foreign@.len() implies
            (#[trigger] foreign@[i]).original_id@ != old.original_id@ by { assert(i == 0); }
        assert(!replay_physical_point(&old, foreign@, 10));
    }
    assert(replay_ranges_contain(good@, good.len() as int, 10) && !replay_ranges_contain(wrong@, wrong.len() as int, 10)); // checks replay_physical_ranges_rule as replay_physical_ranges with measured_replay_rules::equal_intervals_only_count_for_the_original_segment in measured_replay_boundary::physical_replacement_keeps_the_eligible_interval_union
}

pub fn every_relevant_old_interval_must_still_be_covered() {
    proof { reveal_strlit("same"); reveal_strlit("foreign"); }
    let old = [physical("same", 7, true)];
    let matching = [physical("same", 8, true)];
    let foreign = [physical("foreign", 8, true)];
    let covered = replay_retains_physical(&old, &matching, "sandbox", "owner", 2);
    let missing = replay_retains_physical(&old, &foreign, "sandbox", "owner", 2);
    proof {
        assert(replay_support_successor_rule(old@[0].original_id, &old@[0].assignment, matching@[0].original_id,
            &matching@[0].assignment, MeasuredReplayWitness::Physical, true));
        assert(replay_range_contains(matching@[0].range, 10));
        assert(replay_physical_point(&old@[0], matching@, 10));
        assert forall |point: int| 10 <= point < 11 implies
            #[trigger] replay_physical_point(&old@[0], matching@, point) by { assert(point == 10); }
        assert(replay_physical_row_covered(&old@[0], matching@));
        assert forall |i: int| 0 <= i < foreign@.len() implies
            (#[trigger] foreign@[i]).original_id@ != old@[0].original_id@ by { assert(i == 0); }
        assert(!replay_physical_point(&old@[0], foreign@, 10));
        assert(!replay_physical_row_covered(&old@[0], foreign@));
    }
    assert(covered && !missing); // checks replay_retains_physical_rule as replay_retains_physical with measured_replay_rules::every_relevant_old_interval_must_still_be_covered in measured_replay_boundary::physical_retention_requires_every_relevant_previous_interval
}


pub fn a_sample_requires_its_actual_successor_binding() {
    proof { reveal_strlit("binding"); reveal_strlit("foreign"); }
    let old = physical("same", 7, true);
    let current = [physical("same", 8, false)];
    let matching = replay_sample_successor(&old, &current, "binding");
    let wrong = replay_sample_successor(&old, &current, "foreign");
    proof {
        assert(replay_support_successor_rule(old.original_id, &old.assignment, current@[0].original_id,
            &current@[0].assignment, MeasuredReplayWitness::Observation("binding"), true));
        assert(replay_has_sample_successor(&old, current@, "binding"));
        assert forall |i: int| 0 <= i < current@.len() implies
            (#[trigger] current@[i]).assignment.binding.id@ != "foreign"@ by { assert(i == 0); }
        assert(!replay_has_sample_successor(&old, current@, "foreign"));
    }
    assert(matching && !wrong); // checks replay_sample_successor_rule as replay_sample_successor with measured_replay_rules::a_sample_requires_its_actual_successor_binding in measured_replay_boundary::sample_successor_matches_the_actual_observation
}

pub fn sample_ranges_belong_only_to_the_requested_metric() {
    let old = physical("same", 7, true);
    let current = [physical("same", 8, false)];
    let rows = [MeasuredSampleSpan { binding_id: "binding", metric: 2, range: Range { from: 10, to: 11 } }];
    let matching = replay_sample_ranges(&old, &current, &rows, 2);
    let wrong = replay_sample_ranges(&old, &current, &rows, 1);
    proof {
        assert(replay_support_successor_rule(old.original_id, &old.assignment, current@[0].original_id,
            &current@[0].assignment, MeasuredReplayWitness::Observation(rows@[0].binding_id), true));
        assert(replay_has_sample_successor(&old, current@, rows@[0].binding_id));
        assert(replay_range_contains(rows@[0].range, 10));
        assert(replay_sample_point(&old, current@, rows@, 2, 10));
        assert forall |i: int| 0 <= i < rows@.len() implies (#[trigger] rows@[i]).metric != 1 by { assert(i == 0); }
        assert(!replay_sample_point(&old, current@, rows@, 1, 10));
    }
    assert(replay_ranges_contain(matching@, matching.len() as int, 10) && !replay_ranges_contain(wrong@, wrong.len() as int, 10)); // checks replay_sample_ranges_rule as replay_sample_ranges with measured_replay_rules::sample_ranges_belong_only_to_the_requested_metric in measured_replay_boundary::sample_ranges_cannot_borrow_another_metric
}

pub fn a_retained_sample_span_needs_replacement_coverage() {
    let old = physical("same", 7, true);
    let current = [physical("same", 8, false)];
    let span = Range { from: 10, to: 11 };
    let mut spans = Vec::new();
    spans.push(span);
    let sample = MeasuredRetainedSample { binding_id: "binding", metric: 2, spans };
    let rows = [MeasuredSampleSpan { binding_id: "binding", metric: 2, range: span }];
    let empty: &[MeasuredSampleSpan<'_>] = &[];
    let covered = replay_observation_covered(&old, &sample, &current, &rows);
    let lost = replay_observation_covered(&old, &sample, &current, empty);
    proof {
        assert(replay_support_successor_rule(old.original_id, &old.assignment, current@[0].original_id,
            &current@[0].assignment, MeasuredReplayWitness::Observation(rows@[0].binding_id), true));
        assert(replay_has_sample_successor(&old, current@, rows@[0].binding_id));
        assert(replay_range_contains(rows@[0].range, 10));
        assert(replay_sample_point(&old, current@, rows@, 2, 10));
        assert forall |point: int| 10 <= point < 11 implies
            #[trigger] replay_sample_point(&old, current@, rows@, 2, point) by { assert(point == 10); }
        assert(replay_sample_span_covered(&old, span, current@, rows@, 2));
        assert(sample.spans@.len() == 1);
        assert(sample.spans@[0] == span);
        assert(replay_sample_row_covered(&old, &sample, current@, rows@));
        assert(!replay_sample_point(&old, current@, empty@, 2, 10));
        assert(!replay_sample_span_covered(&old, span, current@, empty@, 2));
        assert(!replay_sample_row_covered(&old, &sample, current@, empty@));
    }
    assert(covered && !lost); // checks replay_observation_covered_rule as replay_observation_covered with measured_replay_rules::a_retained_sample_span_needs_replacement_coverage in measured_replay_boundary::each_retained_sample_span_needs_coverage
}

pub fn even_an_empty_sample_must_refer_to_a_retained_segment() {
    let old = [MeasuredRetainedSample { binding_id: "binding", metric: 2, spans: Vec::new() }];
    let absent: &[MeasuredReplaySegment<'_, MeasuredPhysicalSupport<'_>>] = &[];
    let wrong = replay_retains_samples(absent, &old, &[], &[], 2);
    let ignored = replay_retains_samples(absent, &old, &[], &[], 1);
    assert(!wrong && ignored); // checks replay_retains_samples_rule as replay_retains_samples with measured_replay_rules::even_an_empty_sample_must_refer_to_a_retained_segment in measured_replay_boundary::sample_replay_requires_the_original_stored_segment
}

fn no_metric_evidence(_: usize) -> (evidence: bool)
    ensures !evidence
{
    false
}

pub fn malformed_coverage_cannot_admit_the_metric() {
    let valid = [b'7'];
    let invalid = [b'x'];
    let old = MeasuredReplayMetricInput { coverage: &valid, quantity: None };
    let corrupt = MeasuredReplayMetricInput { coverage: &invalid, quantity: None };
    let accepted = measured_replay_probe(&old, &old);
    let refused = measured_replay_probe(&old, &corrupt);
    proof {
        assert(valid@ =~= seq![b'7']);
        assert(invalid@ =~= seq![b'x']);
        reveal_with_fuel(decimal_prefix, 3);
        assert(decimal_prefix(valid@.subrange(0, 1)) == 7);
        assert forall |i: int| 0 <= i <= 1 implies
            #[trigger] decimal_prefix(valid@.subrange(0, i)) <= u128::MAX by {
            if i == 0 {
                assert(valid@.subrange(0, i) =~= Seq::<u8>::empty());
            } else {
                assert(i == 1);
            }
        }
        assert(measured_replay_decimal_rule(valid@, Some(7)));
        assert(!measured_replay_decimal_rule(valid@, None));
        assert(measured_replay_decimal_rule(invalid@, None));
        assert forall |amount: u128| #[trigger] measured_replay_decimal_rule(valid@, Some(amount))
            implies amount == 7 by {}
        assert forall |amount: u128| !#[trigger] measured_replay_decimal_rule(invalid@, Some(amount)) by {}
    }
    assert((accepted matches Some(reason) && reason is Retained) && refused.is_none()); // checks measured_replay_probe_rule as measured_replay_probe with measured_replay_rules::malformed_coverage_cannot_admit_the_metric in measured_replay_boundary::refresh_probe_decodes_both_actual_coverage_fields
}

pub fn later_corruption_cannot_overtake_the_first_corrupt_metric() {
    let valid = [b'7'];
    let invalid = [b'x'];
    let previous = [
        MeasuredReplayMetricInput { coverage: &invalid, quantity: None },
        MeasuredReplayMetricInput { coverage: &invalid, quantity: None },
        MeasuredReplayMetricInput { coverage: &valid, quantity: None },
    ];
    let current = [
        MeasuredReplayMetricInput { coverage: &valid, quantity: None },
        MeasuredReplayMetricInput { coverage: &valid, quantity: None },
        MeasuredReplayMetricInput { coverage: &valid, quantity: None },
    ];
    let result = measured_replay_metrics(&previous, &current, no_metric_evidence, no_metric_evidence);
    proof {
        assert(previous@[0].coverage@[0] == b'x');
        assert(measured_replay_decimal_rule(previous@[0].coverage@, None));
        assert forall |value: u128| !#[trigger] measured_replay_decimal_rule(previous@[0].coverage@, Some(value)) by {}
        assert forall |probe: MeasuredRefreshMetric|
            !#[trigger] measured_replay_probe_rule(&previous@[0], &current@[0], Some(probe)) by {}
        assert(!measured_replay_metric_passes(
            &previous@[0], &current@[0], 0, no_metric_evidence, no_metric_evidence,
        ));
        assert(measured_replay_metrics_rule(previous@, current@, no_metric_evidence, no_metric_evidence, result));

    }
    assert(result matches Err(MeasuredReplayMetricFailure::Corrupt(0usize))); // checks measured_replay_metrics_rule as measured_replay_metrics with measured_replay_rules::later_corruption_cannot_overtake_the_first_corrupt_metric in measured_replay_boundary::refresh_keeps_first_failure_and_only_requests_needed_evidence
}

}
