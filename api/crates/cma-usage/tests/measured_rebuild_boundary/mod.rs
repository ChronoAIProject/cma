use cma_usage::measured_completeness_rules::{
    measured_rebuild_coordinate, measured_rebuild_due, measured_rebuild_finish,
    measured_rebuild_scan, measured_source_scope, MeasuredRebuildCoordinate, MeasuredSource,
};

#[test]
fn rebuild_coordinates_keep_the_stored_error_precedence() {
    let source = "00000000-0000-4000-0000-000000000001";
    assert!(matches!(
        measured_rebuild_coordinate(Some(source), Some(120)),
        MeasuredRebuildCoordinate::Ready { source: original, minute: 120 } if original == source
    ));
    assert!(matches!(
        measured_rebuild_coordinate(Some("wrong"), Some(-60)),
        MeasuredRebuildCoordinate::Unavailable
    ));
    assert!(matches!(
        measured_rebuild_coordinate(None, Some(120)),
        MeasuredRebuildCoordinate::Unavailable
    ));
    assert!(matches!(
        measured_rebuild_coordinate(Some(source), Some(121)),
        MeasuredRebuildCoordinate::Corrupt
    ));
    assert!(matches!(
        measured_rebuild_coordinate(Some("wrong"), Some(120)),
        MeasuredRebuildCoordinate::Corrupt
    ));
}

#[cfg(feature = "reporting")]
#[test]
fn projected_rebuild_id_matches_the_original_bson_comparison() {
    use cma_usage::measured_completeness_rules::measured_rebuild_stored_key;
    use mongodb::bson::doc;
    const FIELD: &str = "usage_completeness_rebuild_v1";
    let id = "namespace/source/000000000000003c";
    let expected = doc! {FIELD:id};
    for actual in [
        doc! {FIELD:id},
        doc! {FIELD:id, "unknown":1},
        doc! {FIELD:"namespace/source/000000000000003d"},
        doc! {FIELD:60_i64},
        doc! {"different_field":id},
        doc! {},
    ] {
        assert_eq!(
            measured_rebuild_stored_key(actual.len(), actual.get_str(FIELD).ok(), id),
            actual == expected,
            "stored BSON: {actual:?}",
        );
    }
}

#[test]
fn rebuild_scan_and_deadlines_keep_the_existing_boundaries() {
    assert!(measured_rebuild_scan(false).is_none());
    let scan = measured_rebuild_scan(true).expect("an enabled scan has namespace bounds");
    assert_eq!((scan.lower_suffix, scan.upper_suffix), ("/", "0"));
    assert_eq!(measured_rebuild_due(1_000, 60_000), (61_000, false));
    assert_eq!(measured_rebuild_due(1_000, 30_000), (31_000, false));
    assert_eq!(
        measured_rebuild_due(i64::MAX - 30_000, 30_000),
        (i64::MAX, false)
    );
    assert_eq!(
        measured_rebuild_due(i64::MAX, 30_000),
        (i64::MIN + 29_999, true)
    );
}

#[test]
fn rebuild_keeps_the_first_error_after_attempting_release() {
    assert_eq!(
        measured_rebuild_finish(Err("work"), Err("release")),
        Err("work")
    );
    assert_eq!(
        measured_rebuild_finish(Ok(()), Err("release")),
        Err("release")
    );
    assert_eq!(measured_rebuild_finish(Err("work"), Ok(())), Err("work"));
    assert_eq!(measured_rebuild_finish::<&str>(Ok(()), Ok(())), Ok(()));
}

#[test]
fn source_scope_preserves_legacy_arithmetic_order_and_release_values() {
    let source = MeasuredSource {
        epoch: "epoch",
        owner: "owner",
        sandbox: "sandbox",
    };
    let foreign = MeasuredSource {
        epoch: "foreign",
        owner: "owner",
        sandbox: "sandbox",
    };
    let last_without_start_overflow = u64::MAX / 1000;
    let start = last_without_start_overflow * 1000;
    let next = last_without_start_overflow + 60;
    let wrapped_end = next.wrapping_mul(1000);
    let matches = measured_source_scope(
        &source,
        &source,
        last_without_start_overflow,
        start,
        wrapped_end,
    );
    assert!(matches.source_matches && matches.clock_overflow);
    assert_eq!(matches.next_minute, next);
    let start_mismatch = measured_source_scope(
        &source,
        &source,
        last_without_start_overflow,
        0,
        wrapped_end,
    );
    assert!(!start_mismatch.source_matches && !start_mismatch.clock_overflow);
    let start_overflow = measured_source_scope(&source, &source, u64::MAX, 0, 0);
    assert!(!start_overflow.source_matches && start_overflow.clock_overflow);
    let wrong_identity = measured_source_scope(&source, &foreign, u64::MAX, 0, 0);
    assert!(!wrong_identity.source_matches && !wrong_identity.clock_overflow);
}

#[test]
fn measured_hold_requires_an_existing_statement() {
    use cma_usage::measured_completeness_rules::{measured_hold_write, MeasuredHoldWrite};
    assert!(matches!(
        measured_hold_write(None::<u8>, Some("held"), -1),
        MeasuredHoldWrite::Skip
    ));
    assert!(matches!(
        measured_hold_write(Some(42u8), None, -1),
        MeasuredHoldWrite::Skip
    ));
    assert!(matches!(
        measured_hold_write(Some(42u8), Some("held"), -1),
        MeasuredHoldWrite::Corrupt
    ));
    assert!(matches!(
        measured_hold_write(Some(42u8), Some("held"), 0),
        MeasuredHoldWrite::Stage {
            previous: 42,
            reason: "held",
            revision: 0
        }
    ));
}

#[test]
fn binding_revisions_match_legacy_sort_and_dedup() {
    use cma_usage::{
        measured_completeness_rules::{
            measured_binding_revisions, MeasuredBindingRevision, MeasuredBindingScope,
        },
        sandbox_metrics::BindingKind,
    };

    let expected = MeasuredBindingScope {
        kind: BindingKind::Compute,
        sandbox: "a",
        owner: "owner",
    };
    let first_batch = [
        (BindingKind::Compute, "a", "owner", 7),
        (BindingKind::Compute, "a", "owner", 2),
        (BindingKind::Compute, "a", "owner", 7),
        (BindingKind::Home, "a", "owner", 3),
        (BindingKind::Compute, "other", "owner", 4),
        (BindingKind::Compute, "a", "other", 5),
        (BindingKind::Compute, "a", "owner", u64::MAX),
        (BindingKind::Compute, "a", "owner", 0),
    ];
    let entries: Vec<_> = first_batch
        .iter()
        .copied()
        .cycle()
        .take(64)
        .map(|(kind, sandbox, owner, revision)| MeasuredBindingRevision {
            scope: MeasuredBindingScope {
                kind,
                sandbox,
                owner,
            },
            revision,
        })
        .collect();
    let mut legacy: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry.scope.kind == expected.kind
                && entry.scope.sandbox == expected.sandbox
                && entry.scope.owner == expected.owner
        })
        .map(|entry| entry.revision)
        .collect();
    legacy.sort_unstable();
    legacy.dedup();

    let selected = measured_binding_revisions(&entries, &expected);
    assert_eq!(selected, legacy);
    assert_eq!(selected, [0, 2, 7, u64::MAX]);
    assert!(measured_binding_revisions(&[], &expected).is_empty());
}

#[test]
fn measured_contribution_order_and_scope_are_exact() {
    use cma_usage::{
        completeness_contract::Dimension,
        measured_completeness_rules::{
            measured_contribution_plan, measured_metric_slots, MeasuredContribution,
            MeasuredContributionAction,
        },
        sandbox_metrics::Range,
    };
    assert_eq!(
        measured_metric_slots(),
        [
            (Dimension::Cpu, 0),
            (Dimension::Memory, 1),
            (Dimension::Disk, 2)
        ],
    );
    let contribution = MeasuredContribution {
        dimension: Dimension::Cpu,
        id: "runtime",
        generation: "7",
        interval_ms: Range {
            from: 1_250,
            to: 3_501,
        },
    };
    assert!(matches!(
        measured_contribution_plan(Dimension::Disk, &contribution, None),
        MeasuredContributionAction::Skip
    ));
    assert!(matches!(
        measured_contribution_plan(Dimension::Cpu, &contribution, Some(("runtime", "8"))),
        MeasuredContributionAction::Hold
    ));
    assert!(matches!(
        measured_contribution_plan(Dimension::Cpu, &contribution, Some(("runtime", "7"))),
        MeasuredContributionAction::Update(Range { from: 1, to: 3 })
    ));
}

#[test]
fn retained_heads_and_manifests_require_exact_custody() {
    use cma_usage::{
        completeness_publication_rules::CompletenessBindings,
        measured_completeness_rules::{
            measured_manifest_scope, measured_rebuild_head, measured_resource_matches,
            newer_measured_hold, optional_measured_text, MeasuredHead, MeasuredHold,
            MeasuredManifestScope, MeasuredRebuildScope,
        },
    };

    let bindings = || CompletenessBindings {
        compute: Some("runtime"),
        compute_generation: Some(7),
        home: Some("home"),
        home_generation: Some("v1"),
    };
    let replaced = CompletenessBindings {
        home_generation: Some("v2"),
        ..bindings()
    };
    assert!(optional_measured_text(Some("v1"), Some("v1")));
    assert!(!optional_measured_text(Some("v1"), None));
    assert!(measured_resource_matches(&bindings(), &bindings()));
    assert!(!measured_resource_matches(&bindings(), &replaced));
    let head = || MeasuredHead {
        fact_id: "fact",
        revision: 7,
        event: "event",
        digest: "digest",
        evidence: "evidence",
        input_digest: "input",
        resource: bindings(),
    };
    let changed = MeasuredHead {
        digest: "changed",
        ..head()
    };
    assert!(measured_rebuild_head(&head(), &head()));
    assert!(!measured_rebuild_head(&head(), &changed));
    let successor = MeasuredHead {
        revision: 8,
        ..changed
    };
    assert!(measured_rebuild_head(&head(), &successor));
    assert!(!measured_rebuild_head(&successor, &head()));

    let target = MeasuredRebuildScope {
        minute: 60,
        stream: "stream",
        source: "source",
        epoch: "epoch",
        owner: "owner",
        namespace: "namespace",
        resource: bindings(),
    };
    let saved = || MeasuredManifestScope {
        version: 1,
        hold: None,
        minute: 60,
        stream: "stream",
        source: "source",
        epoch: "epoch",
        owner: "owner",
        namespace: "namespace",
        resource: bindings(),
    };
    assert!(measured_manifest_scope(&saved(), &target));
    assert!(!measured_manifest_scope(
        &MeasuredManifestScope {
            source: "foreign",
            ..saved()
        },
        &target
    ));
    assert!(!measured_manifest_scope(
        &MeasuredManifestScope {
            hold: Some("refresh"),
            ..saved()
        },
        &target
    ));
    let hold = MeasuredHold {
        reason: Some("refresh"),
        mapping_revision: Some(8),
    };
    assert!(newer_measured_hold(&hold, 7));
    assert!(!newer_measured_hold(&hold, 8));
}

#[test]
fn measured_binding_quality_and_retry_keep_the_original_case() {
    use cma_usage::{
        completeness_contract::{Coverage, Dimension},
        completeness_outcomes::Outcome,
        completeness_publication_rules::{CompletenessBindings, CompletenessResource},
        measured_completeness_rules::{
            measured_binding_kind, measured_binding_scope, measured_extent_matches,
            measured_metric_quality, measured_physical_binding, measured_rebuild_write,
            measured_same_contribution, measured_selected_resource, MeasuredBindingScope,
            MeasuredRebuildWrite,
        },
        sandbox_metrics::{BindingKind, ProofStatus},
        sandbox_usage_evidence::MeasuredQuality,
    };
    let expected = MeasuredBindingScope {
        kind: BindingKind::Compute,
        sandbox: "a",
        owner: "owner",
    };
    let foreign = MeasuredBindingScope {
        kind: BindingKind::Compute,
        sandbox: "a",
        owner: "other",
    };
    assert_eq!(
        measured_binding_kind(Dimension::Memory),
        BindingKind::Compute
    );
    assert_eq!(measured_binding_kind(Dimension::Disk), BindingKind::Home);
    assert!(measured_binding_scope(&expected, &expected));
    assert!(!measured_binding_scope(&foreign, &expected));
    assert!(measured_physical_binding(
        &expected,
        &expected,
        ProofStatus::Verified
    ));
    assert!(!measured_physical_binding(
        &expected,
        &expected,
        ProofStatus::Unattributed
    ));
    let bindings = CompletenessBindings {
        compute: Some("runtime"),
        compute_generation: Some(7),
        home: Some("home"),
        home_generation: Some("v1"),
    };
    assert!(matches!(
        measured_selected_resource(Dimension::Disk, &bindings),
        CompletenessResource::Home {
            id: "home",
            generation: "v1"
        },
    ));
    assert!(matches!(
        measured_selected_resource(Dimension::Cpu, &bindings),
        CompletenessResource::Compute {
            id: "runtime",
            generation: 7
        },
    ));
    assert!(measured_same_contribution(
        Some(("runtime", "7")),
        "runtime",
        "7"
    ));
    assert!(!measured_same_contribution(
        Some(("runtime", "7")),
        "runtime",
        "8"
    ));
    assert_eq!(
        measured_metric_quality(MeasuredQuality::Observed, Some("0")),
        Coverage::ObservedZero
    );
    assert_eq!(
        measured_metric_quality(MeasuredQuality::Observed, Some("00")),
        Coverage::Observed
    );
    assert_eq!(
        measured_metric_quality(MeasuredQuality::Missing, Some("0")),
        Coverage::Missing
    );
    assert!(measured_extent_matches("180000", "180000"));
    assert!(!measured_extent_matches("180000", "0180000"));
    assert!(matches!(
        measured_rebuild_write(Outcome::Retry("pending")),
        MeasuredRebuildWrite::Upsert { delay_ms: 60_000 }
    ));
    assert!(matches!(
        measured_rebuild_write(Outcome::Held("refresh")),
        MeasuredRebuildWrite::Delete
    ));
    assert!(matches!(
        measured_rebuild_write(Outcome::Staged),
        MeasuredRebuildWrite::Delete
    ));
}

#[test]
fn only_unclaimed_measured_ranges_are_residual() {
    use cma_usage::{
        measured_completeness_rules::{
            measured_any_contains, measured_extent_millis, measured_residual_cell,
            measured_residual_ranges,
        },
        sandbox_metrics::Range,
    };
    let bucket = Range { from: 10, to: 40 };
    let owned = [Range { from: 20, to: 25 }];
    let physical = [bucket];
    let unowned = Range { from: 10, to: 20 };
    assert!(measured_any_contains(&physical, unowned));
    assert!(!measured_any_contains(&owned, unowned));
    assert!(measured_residual_cell(&physical, &owned, bucket, unowned));
    assert!(!measured_residual_cell(&physical, &owned, bucket, owned[0]));
    let residual = measured_residual_ranges(&physical, &owned, bucket);
    assert_eq!(residual, [unowned, Range { from: 25, to: 40 }]);
    assert_eq!(measured_extent_millis(&owned, &residual), Some(30_000));
}

#[test]
fn staging_refuses_scope_before_timeline_changes() {
    use cma_usage::{
        measured_completeness_rules::{measured_stage_scope, MeasuredStageScope},
        sandbox_metrics::Range,
    };
    let measured = MeasuredSource {
        epoch: "e",
        owner: "owner",
        sandbox: "sandbox",
    };
    let foreign = MeasuredSource {
        epoch: "e",
        owner: "other",
        sandbox: "sandbox",
    };
    let bounds = Range {
        from: 60_000,
        to: 120_000,
    };
    assert!(matches!(
        measured_stage_scope(&foreign, &measured, 60, bounds, 2, 1),
        (MeasuredStageScope::SourceMismatch, false)
    ));
    assert!(matches!(
        measured_stage_scope(&measured, &measured, 60, bounds, 2, 1),
        (MeasuredStageScope::TimelineChanged, false)
    ));
    assert!(matches!(
        measured_stage_scope(&measured, &measured, 60, bounds, 2, 2),
        (
            MeasuredStageScope::Ready(Range { from: 60, to: 120 }),
            false
        )
    ));
}

#[test]
fn missing_records_and_refresh_holds_keep_separate_retry_reasons() {
    use cma_usage::{
        completeness_outcomes::Outcome,
        measured_completeness_rules::{
            measured_record_ready, measured_refresh_wait, MeasuredRecordRead,
        },
    };
    assert_eq!(
        measured_record_ready::<u8>(MeasuredRecordRead::AllocatedStatement(None)),
        Err(Outcome::Retry("allocated_statement_pending"))
    );
    assert_eq!(
        measured_record_ready::<u8>(MeasuredRecordRead::FrozenFact(None)),
        Err(Outcome::Retry("measured_manifest_missing"))
    );
    assert_eq!(
        measured_record_ready::<u8>(MeasuredRecordRead::ResidualResource(None)),
        Err(Outcome::Retry("residual_resource_missing"))
    );
    assert_eq!(
        measured_record_ready::<u8>(MeasuredRecordRead::RetainedManifest(None)),
        Err(Outcome::Retry("retained_manifest_pending"))
    );
    assert_eq!(
        measured_record_ready(MeasuredRecordRead::RetainedManifest(Some(9u8))),
        Ok(9)
    );
    assert_eq!(
        measured_refresh_wait(Some(7u8)),
        Some(Outcome::Retry("refresh_hold_pending"))
    );
    assert_eq!(measured_refresh_wait::<u8>(None), None);
}

#[test]
fn publication_requires_a_revision_and_retained_digest() {
    use cma_usage::{
        completeness_outcomes::Outcome,
        measured_completeness_rules::{
            measured_publish_position, measured_stage_outcome, MeasuredStageScope,
        },
        sandbox_metrics::Range,
    };
    assert_eq!(
        measured_stage_outcome(MeasuredStageScope::SourceMismatch),
        Err(Outcome::Held("source_scope_mismatch"))
    );
    assert_eq!(
        measured_stage_outcome(MeasuredStageScope::TimelineChanged),
        Err(Outcome::Retry("timeline_count_changed"))
    );
    let bucket = Range { from: 60, to: 120 };
    assert_eq!(
        measured_stage_outcome(MeasuredStageScope::Ready(bucket)),
        Ok(bucket)
    );
    let position = measured_publish_position(0, Some("previous"))
        .expect("zero mapping revision reaches statement validation");
    assert_eq!((position.revision, position.digest), (0, "previous"));
    assert!(measured_publish_position(-1, Some("previous")).is_none());
    assert!(measured_publish_position(3, None).is_none());
}

#[test]
fn rebuild_key_keeps_legacy_bytes_and_fixed_lower_hex() {
    use cma_usage::measured_completeness_rules::measured_rebuild_key;

    for (namespace, source) in [("digest", "stream"), ("", ""), ("prefix", "source-é")] {
        let mut minute = 0_u64;
        for _ in 0..1_000 {
            assert_eq!(
                measured_rebuild_key(namespace, source, minute),
                format!("{namespace}/{source}/{minute:016x}")
            );
            minute = minute
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
        }
        assert_eq!(
            measured_rebuild_key(namespace, source, u64::MAX),
            format!("{namespace}/{source}/ffffffffffffffff")
        );
    }
}

#[test]
fn capture_checks_revision_before_reading_the_original_bytes() {
    use cma_usage::measured_completeness_rules::measured_capture_digest;

    let capture = (4, "digest");
    let revision = |capture: &(u64, &str)| capture.0;
    let digest = |capture: &(u64, &str)| Ok::<_, u8>(capture.1.to_owned());
    assert_eq!(
        measured_capture_digest(&capture, 4, "digest", revision, digest),
        Ok(true)
    );
    assert_eq!(
        measured_capture_digest(&capture, 4, "changed", revision, digest),
        Ok(false)
    );
    assert_eq!(
        measured_capture_digest(&capture, 3, "digest", revision, |_| -> Result<String, u8> {
            panic!("a stale capture must not be serialized")
        }),
        Ok(false)
    );
    assert_eq!(
        measured_capture_digest(&capture, 4, "digest", revision, |_| Err(19)),
        Err(19)
    );
}

#[cfg(feature = "reporting")]
#[test]
fn capture_digest_uses_the_exact_serialized_usage_record() {
    use cma_types::{SandboxId, SubjectId};
    use cma_usage::{
        allocated_stream_records::{hash, Captured, ResourceSnapshot},
        measured_completeness_rules::measured_capture_digest,
        sandbox_usage::{Allocation, UsageEvent, UsageEventKind},
    };

    let mut capture = Captured {
        stream_id: "stream".into(),
        source: UsageEvent {
            sandbox_id: SandboxId("box".into()),
            owner: SubjectId::new("owner"),
            revision: 5,
            source_seq: 9,
            kind: UsageEventKind::Checkpoint,
            started_at: 60,
            ended_at: 120,
            allocation: Allocation::default(),
            next_allocation: Allocation::default(),
            status: "active".into(),
            quantity: Default::default(),
        },
        previous_revision: Some(4),
        source_gap: false,
        tracking_started_at: 15,
        complete_lifecycle: true,
        resource: ResourceSnapshot::default(),
    };
    let expected = hash(&serde_json::to_vec(&capture).unwrap());
    let revision = |capture: &Captured| capture.source.revision;
    let digest = |capture: &Captured| serde_json::to_vec(capture).map(|bytes| hash(&bytes));
    assert!(measured_capture_digest(&capture, 5, &expected, revision, digest).unwrap());

    capture.source.source_seq += 1;
    assert!(!measured_capture_digest(&capture, 5, &expected, revision, digest).unwrap());
}
