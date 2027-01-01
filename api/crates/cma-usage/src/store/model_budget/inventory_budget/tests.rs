use super::{charge_row, scan_progress, ScanProgress};

#[test]
fn scan_preserves_exact_limits_and_confirmed_exhaustion() {
    assert_eq!(charge_row(127, 1, 128), Some(128));
    assert_eq!(charge_row(128, 1, 128), None);
    assert_eq!(charge_row(usize::MAX, 1, usize::MAX), None);
    assert_eq!(charge_row(usize::MAX, 0, usize::MAX), Some(usize::MAX));
    assert!(matches!(scan_progress(false, 2, 2), ScanProgress::Limit));
    assert!(matches!(scan_progress(true, 2, 2), ScanProgress::Complete));
    assert!(matches!(scan_progress(false, 1, 2), ScanProgress::Continue));
}
