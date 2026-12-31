use cma_usage::measured_replay_rules::{measured_refresh_stage, MeasuredRefreshStage};

#[test]
fn refresh_first_checks_for_prior_evidence_then_source() {
    assert!(matches!(
        measured_refresh_stage(None::<u8>, Some(6), false, Some(12)),
        MeasuredRefreshStage::Initial
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), None::<u8>, false, None::<u8>),
        MeasuredRefreshStage::Corrupt
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), Some(6), false, None::<u8>),
        MeasuredRefreshStage::Unavailable
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), Some(6), true, None::<u8>),
        MeasuredRefreshStage::Corrupt
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), Some(6), true, Some(12)),
        MeasuredRefreshStage::Compare {
            previous: 6,
            frozen: 12
        }
    ));
}

#[test]
fn retained_identity_rejects_foreign_issuer_sandbox_and_fact_minute() {
    use cma_usage::{
        completeness_publication_rules::CompletenessBindings,
        measured_completeness_rules::{MeasuredManifestScope, MeasuredRebuildScope},
        measured_replay_rules::{
            measured_replay_scope, MeasuredReplayManifest, MeasuredReplayTarget,
        },
    };

    let bindings = || CompletenessBindings {
        compute: None,
        compute_generation: None,
        home: Some("retained-home"),
        home_generation: Some("generation"),
    };
    let mut manifest = MeasuredReplayManifest {
        scope: MeasuredManifestScope {
            version: 1,
            hold: None,
            minute: 60,
            stream: "stream",
            source: "source",
            epoch: "epoch",
            owner: "owner",
            namespace: "namespace",
            resource: bindings(),
        },
        fact_minute: 60,
        issuer: "issuer",
        sandbox: "sandbox",
    };
    let target = MeasuredReplayTarget {
        scope: MeasuredRebuildScope {
            minute: 60,
            stream: "stream",
            source: "source",
            epoch: "epoch",
            owner: "owner",
            namespace: "namespace",
            resource: bindings(),
        },
        issuer: "issuer",
        sandbox: "sandbox",
    };
    assert!(measured_replay_scope(&manifest, &target));
    manifest.fact_minute = 120;
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.fact_minute = 60;
    manifest.issuer = "foreign";
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.issuer = "issuer";
    manifest.sandbox = "other";
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.sandbox = "sandbox";
    manifest.scope.hold = Some("");
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.scope.hold = None;
    manifest.scope.resource.home_generation = Some("different");
    assert!(!measured_replay_scope(&manifest, &target));
}

#[test]
fn refresh_loss_and_preserved_coverage_select_the_original_work() {
    use cma_usage::measured_replay_rules::{measured_refresh_metric, MeasuredRefreshMetric};

    assert_eq!(
        measured_refresh_metric(10, 9, None, None),
        MeasuredRefreshMetric::RequireInvalidation
    );
    assert_eq!(
        measured_refresh_metric(10, 10, None, Some("0")),
        MeasuredRefreshMetric::Retained
    );
    assert_eq!(
        measured_refresh_metric(10, 11, Some("0"), None),
        MeasuredRefreshMetric::RequireInvalidation
    );
    assert_eq!(
        measured_refresh_metric(u128::MAX, u128::MAX, Some("0"), Some("0")),
        MeasuredRefreshMetric::CheckSupport
    );
}

#[cfg(feature = "reporting")]
mod retained;

fn replay_binding(
    id: &str,
    revision: u64,
    verified: bool,
) -> cma_usage::measured_replay_rules::MeasuredReplayBinding<'_> {
    cma_usage::measured_replay_rules::MeasuredReplayBinding {
        id,
        revision,
        physical_key: "physical".into(),
        sandbox: "sandbox",
        owner: "owner",
        home: true,
        verified,
    }
}

#[test]
fn replay_binding_requires_the_same_owner_and_dimension() {
    use cma_usage::measured_replay_rules::replay_binding_relevant;

    let home = replay_binding("a", 7, true);
    assert!(replay_binding_relevant(&home, "sandbox", "owner", 2));
    assert!(!replay_binding_relevant(&home, "sandbox", "foreign", 2));
    assert!(!replay_binding_relevant(&home, "sandbox", "owner", 1));
    assert!(!replay_binding_relevant(&home, "foreign", "owner", 2));
    let unattributed = replay_binding("a", 7, false);
    assert!(!replay_binding_relevant(
        &unattributed,
        "sandbox",
        "owner",
        2
    ));
}

#[test]
fn replay_revocation_requires_a_strictly_newer_fenced_row() {
    use cma_usage::measured_replay_rules::replay_binding_revokes;

    let old = replay_binding("a", 7, true);
    let mut newer = replay_binding("a", 8, false);
    assert!(replay_binding_revokes(&old, &newer));
    assert!(!replay_binding_revokes(
        &old,
        &replay_binding("a", 7, false)
    ));
    assert!(!replay_binding_revokes(&old, &replay_binding("a", 8, true)));
    assert!(!replay_binding_revokes(
        &old,
        &replay_binding("b", 8, false)
    ));
    newer.owner = "foreign";
    assert!(!replay_binding_revokes(&old, &newer));
    newer.owner = "owner";
    newer.sandbox = "foreign";
    assert!(!replay_binding_revokes(&old, &newer));
    newer.sandbox = "sandbox";
    newer.physical_key = "other".into();
    assert!(!replay_binding_revokes(&old, &newer));
}

#[test]
fn replay_requires_a_revocation_for_each_relevant_binding() {
    use cma_usage::measured_replay_rules::measured_bindings_invalidated;

    let previous = [replay_binding("a", 7, true), replay_binding("b", 3, true)];
    let partial = [replay_binding("a", 8, false)];
    let complete = [
        replay_binding("a", 7, false),
        replay_binding("b", 4, false),
        replay_binding("a", 8, false),
    ];
    assert!(!measured_bindings_invalidated(
        &[],
        &complete,
        "sandbox",
        "owner",
        2
    ));
    assert!(!measured_bindings_invalidated(
        &previous,
        &[],
        "sandbox",
        "owner",
        2
    ));
    assert!(!measured_bindings_invalidated(
        &previous, &partial, "sandbox", "owner", 2
    ));
    assert!(measured_bindings_invalidated(
        &previous, &complete, "sandbox", "owner", 2
    ));
}

#[test]
fn binding_ranges_must_cover_every_original_second() {
    use cma_usage::{measured_replay_rules::replay_covers, sandbox_metrics::Range};

    let target = Range { from: 10, to: 12 };
    assert!(replay_covers(
        target,
        &[Range { from: 9, to: 11 }, Range { from: 11, to: 12 }],
    ));
    assert!(!replay_covers(target, &[Range { from: 11, to: 12 }]));
    assert!(!replay_covers(
        Range { from: 10, to: 13 },
        &[Range { from: 9, to: 11 }, Range { from: 12, to: 15 }],
    ));
    assert!(replay_covers(
        target,
        &[Range { from: 9, to: 13 }, Range { from: 11, to: 11 }],
    ));
    assert!(replay_covers(Range { from: 12, to: 12 }, &[]));
    assert!(replay_covers(
        Range {
            from: u64::MAX - 1,
            to: u64::MAX
        },
        &[Range {
            from: u64::MAX - 1,
            to: u64::MAX
        }],
    ));
}

#[test]
fn candidate_must_retain_the_assigned_incarnation() {
    use cma_usage::measured_replay_rules::{replay_same_assignment, MeasuredReplayAssignment};

    let assignment = |revision| MeasuredReplayAssignment {
        binding: replay_binding("a", revision, true),
        deployment: "deployment",
        native_sandbox_uid: "sandbox-uid",
        pod_name: Some("pod"),
        pod_uid: Some("pod-uid"),
        volume_name: "volume",
        volume_uid: "volume-uid",
        claim_uid: "claim-uid",
        runtime_container_id: Some("container"),
        restart_count: Some(1),
        runtime_generation: Some(4),
    };
    let original = assignment(7);
    assert!(replay_same_assignment(&original, &assignment(7)));
    assert!(replay_same_assignment(&original, &assignment(8)));
    assert!(!replay_same_assignment(&original, &assignment(6)));

    let mut candidate = assignment(8);
    candidate.runtime_generation = Some(5);
    assert!(!replay_same_assignment(&original, &candidate));
    candidate.runtime_generation = Some(4);
    candidate.runtime_container_id = None;
    assert!(!replay_same_assignment(&original, &candidate));
    candidate.runtime_container_id = Some("container");
    candidate.binding.owner = "another-owner";
    assert!(!replay_same_assignment(&original, &candidate));
}

#[test]
fn sample_endpoint_keys_keep_fractional_gaps_and_signed_zero() {
    use cma_usage::{
        measured_replay_rules::{replay_covers, replay_sample_key},
        sandbox_metrics::Range,
    };

    let range = |from: f64, to: f64| Range {
        from: replay_sample_key(from.to_bits()),
        to: replay_sample_key(to.to_bits()),
    };
    let after_half = f64::from_bits(0.5_f64.to_bits() + 1);
    let zero_to_one = range(-0.0, 1.0);
    assert_eq!(zero_to_one, range(0.0, 1.0));
    assert!(replay_covers(
        zero_to_one,
        &[range(0.0, 0.5), range(0.5, 1.0)]
    ));
    assert!(!replay_covers(
        zero_to_one,
        &[range(0.0, 0.5), range(after_half, 1.0)]
    ));
    assert!(replay_covers(
        range(-1.0, 1.0),
        &[range(-1.0, -0.0), range(0.0, 1.0)]
    ));
}

#[test]
fn first_retained_segment_wins_on_duplicate_binding_ids() {
    use cma_usage::measured_replay_rules::{replay_first_segment, MeasuredReplaySegment};

    let rows = [
        MeasuredReplaySegment {
            id: "other",
            value: "unrelated",
        },
        MeasuredReplaySegment {
            id: "retained",
            value: "original",
        },
        MeasuredReplaySegment {
            id: "retained",
            value: "later",
        },
    ];
    assert_eq!(replay_first_segment(&rows, "retained"), Some(&"original"));
    assert_eq!(replay_first_segment(&rows, "missing"), None);
    assert_eq!(replay_first_segment::<&str>(&[], "retained"), None);
}

#[test]
fn successor_checks_the_original_id_and_the_matching_proof_source() {
    use cma_usage::measured_replay_rules::{
        replay_support_successor, MeasuredReplayAssignment, MeasuredReplayWitness,
    };

    let assignment = |binding| MeasuredReplayAssignment {
        binding,
        deployment: "deployment",
        native_sandbox_uid: "sandbox-uid",
        pod_name: Some("pod"),
        pod_uid: Some("pod-uid"),
        volume_name: "volume",
        volume_uid: "volume-uid",
        claim_uid: "claim-uid",
        runtime_container_id: Some("container"),
        restart_count: Some(1),
        runtime_generation: Some(4),
    };
    let original = assignment(replay_binding("old", 7, true));
    let mut candidate = assignment(replay_binding("candidate", 8, true));
    let physical = MeasuredReplayWitness::Physical;
    assert!(replay_support_successor(
        "segment", &original, "segment", &candidate, physical
    ));
    assert!(!replay_support_successor(
        "segment",
        &original,
        "foreign",
        &candidate,
        MeasuredReplayWitness::Physical,
    ));
    candidate.binding.verified = false;
    assert!(!replay_support_successor(
        "segment",
        &original,
        "segment",
        &candidate,
        MeasuredReplayWitness::Physical,
    ));
    assert!(replay_support_successor(
        "segment",
        &original,
        "segment",
        &candidate,
        MeasuredReplayWitness::Observation("candidate"),
    ));
    assert!(!replay_support_successor(
        "segment",
        &original,
        "segment",
        &candidate,
        MeasuredReplayWitness::Observation("old"),
    ));
}

#[test]
fn coverage_decimal_matches_the_existing_unsigned_parser() {
    use cma_usage::measured_replay_rules::measured_replay_decimal;

    let cases = [
        ("", None),
        ("+", None),
        ("+00042", Some(42)),
        ("-0", None),
        ("00", Some(0)),
        (" 42", None),
        ("42\n", None),
        ("４２", None),
        ("12,345", None),
        ("340282366920938463463374607431768211455", Some(u128::MAX)),
        ("+0340282366920938463463374607431768211455", Some(u128::MAX)),
        ("340282366920938463463374607431768211456", None),
    ];
    for (text, expected) in cases {
        assert_eq!(text.parse::<u128>().ok(), expected);
        assert_eq!(measured_replay_decimal(text.as_bytes()), expected);
    }
}

fn physical(
    original_id: &str,
    revision: u64,
    verified: bool,
    from: u64,
    to: u64,
) -> cma_usage::measured_replay_rules::MeasuredPhysicalSupport<'_> {
    use cma_usage::{
        measured_replay_rules::{MeasuredPhysicalSupport, MeasuredReplayAssignment},
        sandbox_metrics::Range,
    };

    MeasuredPhysicalSupport {
        original_id,
        assignment: MeasuredReplayAssignment {
            binding: replay_binding("binding", revision, verified),
            deployment: "deployment",
            native_sandbox_uid: "sandbox-uid",
            pod_name: None,
            pod_uid: None,
            volume_name: "volume",
            volume_uid: "volume-uid",
            claim_uid: "claim",
            runtime_container_id: None,
            restart_count: None,
            runtime_generation: None,
        },
        range: Range { from, to },
    }
}

#[test]
fn physical_replacement_keeps_the_eligible_interval_union() {
    use cma_usage::{measured_replay_rules::replay_physical_ranges, sandbox_metrics::Range};

    let old = physical("same", 7, true, 10, 14);
    let candidates = [
        physical("foreign", 8, true, 9, 16),
        physical("same", 6, true, 10, 14),
        physical("same", 7, true, 10, 12),
        physical("same", 8, false, 12, 14),
        physical("same", 8, true, 13, 14),
    ];
    assert_eq!(
        replay_physical_ranges(&old, &candidates),
        vec![Range { from: 10, to: 12 }, Range { from: 13, to: 14 }],
    );
}

#[test]
fn physical_retention_requires_every_relevant_previous_interval() {
    use cma_usage::measured_replay_rules::replay_retains_physical;

    let previous = [
        physical("one", 7, true, 10, 14),
        physical("two", 7, true, 12, 15),
        physical("unverified", 7, false, 9, 16),
    ];
    let complete = [
        physical("one", 7, true, 9, 12),
        physical("one", 8, true, 12, 14),
        physical("two", 8, true, 12, 15),
    ];
    assert!(replay_retains_physical(
        &previous, &complete, "sandbox", "owner", 2
    ));
    assert!(!replay_retains_physical(
        &previous,
        &complete[..2],
        "sandbox",
        "owner",
        2
    ));
    assert!(replay_retains_physical(
        &previous,
        &[],
        "sandbox",
        "owner",
        1
    ));
    assert!(replay_retains_physical(
        &previous,
        &[],
        "sandbox",
        "foreign",
        2
    ));
}

#[test]
fn sample_successor_matches_the_actual_observation() {
    use cma_usage::measured_replay_rules::replay_sample_successor;

    let original = physical("same", 7, true, 10, 11);
    let current = [physical("same", 8, false, 10, 11)];
    assert!(replay_sample_successor(&original, &current, "binding"));
    assert!(!replay_sample_successor(&original, &current, "foreign"));
    assert!(!replay_sample_successor(
        &original,
        &[physical("other", 8, true, 10, 11)],
        "binding",
    ));
    assert!(!replay_sample_successor(
        &original,
        &[physical("same", 6, true, 10, 11)],
        "binding",
    ));
}

#[test]
fn sample_ranges_cannot_borrow_another_metric() {
    use cma_usage::{
        measured_replay_rules::{replay_sample_ranges, MeasuredSampleSpan},
        sandbox_metrics::Range,
    };

    let original = physical("same", 7, true, 10, 11);
    let current = [physical("same", 8, false, 10, 11)];
    let range = Range { from: 10, to: 11 };
    let spans = [
        MeasuredSampleSpan {
            binding_id: "binding",
            metric: 2,
            range,
        },
        MeasuredSampleSpan {
            binding_id: "foreign",
            metric: 2,
            range: Range { from: 11, to: 12 },
        },
    ];
    assert_eq!(
        replay_sample_ranges(&original, &current, &spans, 2),
        vec![range]
    );
    assert!(replay_sample_ranges(&original, &current, &spans, 1).is_empty());
}

#[test]
fn each_retained_sample_span_needs_coverage() {
    use cma_usage::{
        measured_replay_rules::{
            replay_observation_covered, MeasuredRetainedSample, MeasuredSampleSpan,
        },
        sandbox_metrics::Range,
    };

    let original = physical("same", 7, true, 10, 14);
    let current = [physical("same", 8, false, 10, 14)];
    let old = MeasuredRetainedSample {
        binding_id: "binding",
        metric: 2,
        spans: vec![Range { from: 10, to: 12 }, Range { from: 13, to: 14 }],
    };
    let observations = [
        MeasuredSampleSpan {
            binding_id: "binding",
            metric: 2,
            range: Range { from: 10, to: 12 },
        },
        MeasuredSampleSpan {
            binding_id: "binding",
            metric: 2,
            range: Range { from: 13, to: 14 },
        },
    ];
    assert!(replay_observation_covered(
        &original,
        &old,
        &current,
        &observations
    ));
    assert!(!replay_observation_covered(
        &original,
        &old,
        &current,
        &observations[..1]
    ));
}

#[test]
fn sample_replay_requires_the_original_stored_segment() {
    use cma_usage::measured_replay_rules::{
        replay_retains_samples, MeasuredReplaySegment, MeasuredRetainedSample,
    };

    let old = [MeasuredRetainedSample {
        binding_id: "binding",
        metric: 2,
        spans: vec![],
    }];
    let known = [MeasuredReplaySegment {
        id: "binding",
        value: physical("same", 7, true, 10, 14),
    }];
    assert!(replay_retains_samples(&known, &old, &[], &[], 2));
    assert!(!replay_retains_samples(&[], &old, &[], &[], 2));
    assert!(replay_retains_samples(&[], &old, &[], &[], 1));
}

#[test]
fn refresh_probe_decodes_both_actual_coverage_fields() {
    use cma_usage::measured_replay_rules::{
        measured_replay_probe, MeasuredRefreshMetric, MeasuredReplayMetricInput,
    };

    let valid = MeasuredReplayMetricInput {
        coverage: b"+0007",
        quantity: Some("unchanged"),
    };
    let invalid = MeasuredReplayMetricInput {
        coverage: b"7x",
        quantity: Some("unchanged"),
    };
    let lower = MeasuredReplayMetricInput {
        coverage: b"6",
        quantity: Some("unchanged"),
    };
    assert_eq!(
        measured_replay_probe(&valid, &valid),
        Some(MeasuredRefreshMetric::CheckSupport)
    );
    assert_eq!(
        measured_replay_probe(&valid, &lower),
        Some(MeasuredRefreshMetric::RequireInvalidation)
    );
    assert_eq!(measured_replay_probe(&valid, &invalid), None);
    assert_eq!(measured_replay_probe(&invalid, &valid), None);
}

#[test]
fn refresh_keeps_first_failure_and_only_requests_needed_evidence() {
    use cma_usage::measured_replay_rules::{
        measured_replay_metrics, MeasuredReplayMetricFailure, MeasuredReplayMetricInput,
    };
    use std::cell::RefCell;

    let input = |coverage: &'static [u8]| MeasuredReplayMetricInput {
        coverage,
        quantity: Some("quantity"),
    };
    let previous = [input(&b"7"[..]), input(&b"invalid"[..]), input(&b"7"[..])];
    let current = [input(&b"6"[..]), input(&b"7"[..]), input(&b"7"[..])];
    let calls = RefCell::new(Vec::new());
    let support = |metric| {
        calls.borrow_mut().push(("support", metric));
        false
    };
    let recorded = &calls;
    let revoke = move |allowed| {
        move |metric| {
            recorded.borrow_mut().push(("revoke", metric));
            allowed
        }
    };
    assert_eq!(
        measured_replay_metrics(&previous, &current, support, revoke(false)),
        Err(MeasuredReplayMetricFailure::EvidenceLoss(0)),
    );
    assert_eq!(calls.borrow().as_slice(), &[("revoke", 0)]);
    calls.borrow_mut().clear();
    assert_eq!(
        measured_replay_metrics(&previous, &current, support, revoke(true)),
        Err(MeasuredReplayMetricFailure::Corrupt(1)),
    );
    assert_eq!(calls.borrow().as_slice(), &[("revoke", 0)]);
}
