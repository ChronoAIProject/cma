use cma_usage::{allocated_capture_rules::*, sandbox_usage::UsageEventKind};

#[test]
fn retains_exact_capture_coordinates() {
    assert_eq!(
        capture_link(true, 7, 60, 8, 60, &UsageEventKind::Baseline),
        CaptureLink {
            previous: None,
            gap: false
        },
    );
    assert_eq!(
        capture_link(false, 7, 60, 8, 60, &UsageEventKind::Checkpoint),
        CaptureLink {
            previous: Some(7),
            gap: false
        },
    );
    assert!(capture_link(false, 7, 60, 8, 60, &UsageEventKind::Baseline).gap);
    assert!(capture_link(false, 7, 59, 8, 60, &UsageEventKind::Checkpoint).gap);
    assert!(capture_link(false, 7, 60, 9, 60, &UsageEventKind::Checkpoint).gap);
    assert!(capture_link(false, u64::MAX, 60, 0, 60, &UsageEventKind::Checkpoint).gap);

    let first = capture_writes(true, 8, 77);
    let append = capture_writes(false, 9, 88);
    assert_eq!(
        first.steps,
        [
            CaptureWrite::Source,
            CaptureWrite::StreamInsert,
            CaptureWrite::CompletenessFence
        ]
    );
    assert_eq!(
        append.steps,
        [
            CaptureWrite::Source,
            CaptureWrite::StreamReplace,
            CaptureWrite::CompletenessFence
        ]
    );
    assert_eq!(
        (first.revision, first.ended, append.revision, append.ended),
        (8, 77, 9, 88)
    );
    let fields = capture_parent_fields("sandbox", "owner", "namespace", "issuer");
    assert_eq!(
        (
            fields.sandbox,
            fields.owner,
            fields.namespace,
            fields.issuer
        ),
        ("sandbox", "owner", "namespace", "issuer")
    );
    assert_eq!(
        capture_key_fields("sandbox", "namespace", 59),
        ("sandbox", "namespace", 59)
    );

    let snapshots = capture_resources("previous", "current");
    assert_eq!(
        (snapshots.retained, snapshots.successor),
        ("previous", "current")
    );
    let released = CaptureHome {
        released: true,
        receipt: Some(("home", "generation")),
    };
    let partial = capture_resource_fields(Some(("runtime", None)), Some(released));
    assert_eq!(
        (partial.runtime_id, partial.runtime_generation),
        (Some("runtime"), None)
    );
    assert_eq!((partial.home_id, partial.home_generation), (None, None));
    let retained = CaptureHome {
        released: false,
        receipt: Some(("home", "generation")),
    };
    let active = capture_resource_fields(Some(("runtime", Some(3))), Some(retained));
    assert_eq!(
        (active.runtime_id, active.runtime_generation),
        (Some("runtime"), Some(3))
    );
    assert_eq!(
        (active.home_id, active.home_generation),
        (Some("home"), Some("generation"))
    );
}
