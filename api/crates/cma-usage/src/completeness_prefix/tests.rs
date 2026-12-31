use super::*;

#[test]
fn projected_prefix_custody() {
    let end = |owner, observed_revision, next_second, held| {
        completed_capture_end(
            CompletedCapture {
                link: CaptureLink {
                    stream: "s",
                    owner,
                    sandbox: "box",
                    revision: observed_revision,
                },
                start: 60,
                end: 120,
                next_second,
                complete: true,
                held,
                gap: false,
            },
            CaptureLink {
                stream: "s",
                owner: "payer",
                sandbox: "box",
                revision: 7,
            },
            (0, 180),
        )
    };
    assert_eq!(end("payer", 7, Some(120), false), Some(120));
    assert_eq!(end("other", 7, Some(120), false), None);
    assert_eq!(end("payer", 8, Some(120), false), None);
    assert_eq!(end("payer", 7, Some(119), false), None);
    assert_eq!(end("payer", 7, Some(120), true), None);
    assert!(multipart_predecessor(9, 8, 7, Some("digest"), "digest"));
    assert!(!multipart_predecessor(9, 10, 9, Some("digest"), "digest"));
    assert!(!multipart_predecessor(9, 8, 6, Some("digest"), "digest"));
    assert!(!multipart_predecessor(9, 8, 7, Some("other"), "digest"));
    assert!(!multipart_predecessor(9, 8, 7, None, "digest"));
}

#[test]
fn closed_allocated_minutes_need_only_their_verified_prefix() {
    assert!(matches!(
        projected_frontier(None, 9, 6),
        ProjectedFrontier::Wait
    ));
    assert!(matches!(
        projected_frontier(Some(7), 9, 6),
        ProjectedFrontier::ReadCapture(7)
    ));
    assert!(matches!(
        projected_frontier(Some(9), 9, 6),
        ProjectedFrontier::AtHead(9)
    ));
    assert!(matches!(
        projected_frontier(Some(10), 9, 6),
        ProjectedFrontier::Invalid
    ));
    assert!(matches!(
        closed_minute(86_340, 80_000, 86_400, false),
        ClosedMinute::Full { end: 86_400 }
    ));
    assert!(matches!(
        closed_minute(86_400, 80_000, 86_430, false),
        ClosedMinute::Wait
    ));
    assert!(matches!(
        closed_minute(86_400, 80_000, 86_430, true),
        ClosedMinute::CheckRetirement {
            end: 86_430,
            next_minute: 86_460
        }
    ));
    assert!(matches!(
        closed_minute(86_401, 80_000, 86_460, true),
        ClosedMinute::Invalid
    ));
    let retired = RetirementEvidence {
        complete: Some(true),
        projection_hold: false,
        source_gap: false,
        ended_at: 86_430,
        status: "retired",
        terminated: true,
        running: false,
        disk_gib: 0,
    };
    assert!(closes_retirement(retired, 86_430));
    let held = RetirementEvidence {
        complete: Some(true),
        projection_hold: false,
        source_gap: true,
        ended_at: 86_430,
        status: "retired",
        terminated: true,
        running: false,
        disk_gib: 0,
    };
    assert!(!closes_retirement(held, 86_430));
}
