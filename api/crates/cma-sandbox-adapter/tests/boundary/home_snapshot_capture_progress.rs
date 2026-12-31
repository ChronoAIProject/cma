use cma_sandbox_adapter::home_snapshot_capture_progress::{
    snapshot_capture_progress, CaptureProgress,
};

#[test]
fn snapshot_progress_preserves_source_before_readiness_and_exact_stamp() {
    let active = "2026-09-10T00:00:00Z";
    let alternate = "2026-09-10T00:00:00.000+00:00";
    assert!(matches!(
        snapshot_capture_progress(None, Some(active), true, true),
        CaptureProgress::RecheckSource {
            reject_prior_ready: true
        }
    ));
    assert!(matches!(
        snapshot_capture_progress(None, Some(active), false, true),
        CaptureProgress::RecheckSource {
            reject_prior_ready: false
        }
    ));
    assert!(matches!(
        snapshot_capture_progress(Some(active), Some(alternate), true, false),
        CaptureProgress::BoundaryChanged
    ));
    assert!(matches!(
        snapshot_capture_progress(Some(active), Some(active), true, false),
        CaptureProgress::ReadyLost
    ));
    assert!(matches!(
        snapshot_capture_progress(Some(active), Some(active), true, true),
        CaptureProgress::Stable
    ));
}
