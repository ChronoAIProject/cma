use cma_sandbox_ops::agent_lifecycle_submission::publish_submission;
use cma_sandbox_ops::lifecycle_submission_rules::{lifecycle_legacy_status, SubmissionOutcome};
use std::time::Duration;
use tokio::sync::Notify;

#[tokio::test(start_paused = true)]
async fn terminal_replay_preserves_bytes_without_waking_the_scheduler() {
    let wake = Notify::new();
    assert_eq!(
        publish_submission(
            &wake,
            "original-op".into(),
            "running".into(),
            Some((422, vec![17])),
            33
        ),
        SubmissionOutcome::Terminal {
            id: "original-op".into(),
            status: 422,
            body: vec![17]
        },
    );
    assert!(tokio::time::timeout(Duration::ZERO, wake.notified())
        .await
        .is_err());
    assert_eq!(
        publish_submission(&wake, "original-op".into(), "running".into(), None, 33),
        SubmissionOutcome::InFlight {
            id: "original-op".into(),
            status: "running".into()
        },
    );
    tokio::time::timeout(Duration::ZERO, wake.notified())
        .await
        .unwrap();
}

#[test]
fn legacy_receipt_changes_label_at_400() {
    assert_eq!(lifecycle_legacy_status(201), "ready");
    assert_eq!(lifecycle_legacy_status(399), "ready");
    assert_eq!(lifecycle_legacy_status(400), "failed");
    assert_eq!(lifecycle_legacy_status(422), "failed");
    assert_eq!(lifecycle_legacy_status(u16::MAX), "failed");
}
