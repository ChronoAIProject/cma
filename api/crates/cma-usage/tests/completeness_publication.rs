use cma_usage::{
    completeness_backfill_rules::*,
    completeness_contract::{Basis, Boundary, Coverage, Dimension},
    completeness_publication_rules::*,
};

#[test]
fn backfill_keeps_minute_order() {
    assert_eq!(
        backfill_minute_choice(120, Some(60), None, 180),
        (120, false)
    );
    assert_eq!(
        backfill_minute_choice(120, Some(60), Some(true), 180),
        (60, true)
    );
    assert_eq!(backfill_minute_choice(120, Some(60), None, 179), (60, true));
    assert_eq!(backfill_progress(120, 120, true), (120, false));
    assert_eq!(backfill_progress(120, 180, false), (180, true));
    assert_eq!(backfill_cursor(None, 125), Some(120));
    assert_eq!(backfill_cursor(Some(None), 125), None);
    assert_eq!(backfill_cursor(Some(Some(-1)), 125), None);
    assert_eq!(backfill_cursor(Some(Some(180)), 125), Some(180));
    assert_eq!(backfill_scope_start(120, 125, 180, true), (125, false));
    assert_eq!(backfill_scope_start(120, 125, 180, false), (125, true));
    assert_eq!(backfill_scope_start(120, 180, 180, true), (180, true));
    assert_eq!(backfill_run(false, "stream"), None);
    assert_eq!(backfill_run(true, "stream"), Some("stream"));
    assert_eq!(
        backfill_source_page(true, "namespace", "after"),
        Some(("namespace", "after", 32))
    );
    assert_eq!(backfill_source_page(false, "namespace", "after"), None);
    assert_eq!(backfill_overlap_read(true, 8, 120), None);
    assert!(backfill_prefix_allowed::<u64>(&None));
    assert!(!backfill_prefix_allowed(&Some(7u64)));
    assert_eq!(backfill_overlap_read(false, 8, 120), Some((8, 120)));
    assert_eq!(
        backfill_prefix_successor(u64::MAX - 1, u64::MAX),
        Some(u64::MAX)
    );
    assert_eq!(backfill_prefix_successor(u64::MAX, u64::MAX), None);
    assert!(backfill_pending_link(Some(8), 8));
    assert!(!backfill_pending_link(Some(7), 8));
    assert_eq!(backfill_previous_part(3), Some(2));
    assert_eq!(backfill_previous_part(2), None);

    let coordinates = backfill_fence_coordinates(true, 9, Some(8), 12)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            coordinates.source_revision,
            coordinates.projected_revision,
            coordinates.sequence
        ),
        (9, Some(8), 12),
    );
    let overflow = i64::MAX as u64 + 1;
    assert!(backfill_fence_coordinates(true, 9, Some(overflow), 12).is_err());
    assert!(
        backfill_fence_coordinates(false, overflow, Some(overflow), overflow)
            .unwrap()
            .is_none()
    );
}

#[test]
fn retained_head_keeps_custody() {
    assert_eq!(completeness_millisecond(60), Some(60_000));
    assert_eq!(completeness_millisecond(i64::MAX as u64 / 1000 + 1), None);
    let head = PreviousCompleteness {
        semantic: Some("same"),
        revision: Some(7),
        digest: Some("digest"),
    };
    assert!(matches!(
        completeness_stage_head(Some(head), "next"),
        CompletenessStage::Write {
            revision: 8,
            previous_digest: Some("digest"),
            insert_head: false
        }
    ));
    let same = PreviousCompleteness {
        semantic: Some("same"),
        revision: None,
        digest: None,
    };
    assert!(matches!(
        completeness_stage_head(Some(same), "same"),
        CompletenessStage::Same
    ));
    let invalid = PreviousCompleteness {
        semantic: Some("different"),
        revision: Some(i64::MAX),
        digest: Some("digest"),
    };
    assert!(matches!(
        completeness_stage_head(Some(invalid), "next"),
        CompletenessStage::Corrupt
    ));
    assert!(completeness_retained_digest(Some("digest"), "digest"));
    assert!(!completeness_retained_digest(None, "digest"));
    assert!(completeness_stage_size(524_288));
    assert!(!completeness_stage_size(524_289));
    assert_eq!(
        completeness_fact_bucket(&[Some("bucket"), None, Some("bucket")], "bucket"),
        Some(0)
    );
    assert_eq!(
        completeness_fact_bucket(&[Some("bucket"), None], "other"),
        None
    );
    assert!(matches!(
        completeness_fact_extent(Some("wrong"), None, "start", "end"),
        FactExtent::Retry
    ));
    assert!(matches!(
        completeness_fact_extent(Some("start"), None, "start", "end"),
        FactExtent::Corrupt
    ));
    let claim = LifecycleClaim {
        stream: "stream",
        owner: "owner",
        sandbox: "sandbox",
        start: 80,
        end: 120,
        cursor: 80,
    };
    let capture = LifecycleCapture {
        stream: "stream",
        owner: "owner",
        sandbox: "sandbox",
        source_gap: false,
        projection_hold: false,
        start: 78,
        end: 121,
        next_second: Some(120),
    };
    assert!(matches!(
        completeness_lifecycle_segment(&claim, &capture),
        LifecycleSegment::Include {
            start: 80,
            end: 120
        }
    ));
    let held = LifecycleCapture {
        projection_hold: true,
        ..capture
    };
    assert!(matches!(
        completeness_lifecycle_segment(&claim, &held),
        LifecycleSegment::Retry
    ));
    let bindings = CompletenessBindings {
        compute: Some("runtime"),
        compute_generation: Some(17),
        home: Some("home"),
        home_generation: Some("generation"),
    };
    assert!(matches!(
        completeness_resource(Dimension::Cpu, true, 1, &bindings),
        CompletenessResource::Compute {
            id: "runtime",
            generation: 17
        }
    ));
    assert!(matches!(
        completeness_resource(Dimension::Disk, false, 1, &bindings),
        CompletenessResource::Home {
            id: "home",
            generation: "generation"
        }
    ));
    assert_eq!(
        completeness_coverage(Some("observed"), Some("0")),
        Some(Coverage::ObservedZero)
    );
    assert_eq!(
        completeness_coverage(Some("observed"), Some("00")),
        Some(Coverage::Observed)
    );
    assert_eq!(completeness_coverage(Some("observed"), None), None);
    assert_eq!(
        completeness_quantity_coordinate(Basis::Measured, Dimension::Cpu),
        ("cpu", "sandbox_cpu_core_nanoseconds_v1")
    );
    assert!(!completeness_resources_present(true, 1, Some(&17), None));
    assert!(completeness_resources_present::<u64>(false, 0, None, None));
    assert_eq!(
        completeness_statement_boundaries(120, 121, 179),
        Some((Boundary::Birth, Boundary::Retirement))
    );
    assert_eq!(completeness_fact_part(3900, 60), Some(1));
    assert_eq!(completeness_fact_part(0, 60), None);
    assert_eq!(
        completeness_semantic_fields(),
        [
            "statement_id",
            "revision",
            "previous_statement_digest",
            "positions"
        ]
    );
    assert!(completeness_projection_through(120, 120));
    assert!(!completeness_projection_through(119, 120));
    assert!(completeness_projection_extent(120, 120));
    assert!(!completeness_projection_extent(121, 120));
    assert!(completeness_capture_capacity(255));
    assert!(!completeness_capture_capacity(256));
    assert!(completeness_prefix_namespace(
        "namespace",
        "namespace",
        "namespace"
    ));
    assert!(!completeness_prefix_namespace(
        "namespace",
        "other",
        "namespace"
    ));
}
