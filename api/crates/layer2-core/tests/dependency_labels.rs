use layer2_core::dependency_diagnostics::response_integrity::{scope, take, Branch};
use layer2_core::dependency_diagnostics::{capture, Dependency, Failure, Reason};

#[tokio::test]
async fn a_request_reports_its_first_failure() {
    let first = Failure::new(Dependency::Runtime, Reason::Timeout);
    let (_, kept) = capture(async {
        first.record();
        Failure::new(Dependency::Storage, Reason::Corrupt).record();
    })
    .await;
    assert_eq!(kept, Some(first));
}

#[tokio::test]
async fn a_rejection_names_only_its_source_file() {
    assert!(file!().contains('/'));
    scope(async {
        Branch::Snapshot.record();
        Branch::Segment.record();
        let kept = take().unwrap();
        assert_eq!(
            (kept.branch, kept.file),
            (Branch::Snapshot, "dependency_labels.rs")
        );
        assert_eq!(take(), None);
    })
    .await;
}
