use cma_sandbox_ops::title_schedule_rules::*;

#[test]
fn title_schedule_gates() {
    assert!(title_discovery_allowed(false, true, 3, 4));
    assert!(!title_discovery_allowed(false, true, 4, 4));
    assert!(!title_discovery_allowed(false, false, 3, 4));
    assert!(!title_discovery_allowed(true, true, 3, 4));
    assert!(!title_discovery_allowed(false, true, 0, 0));

    assert!(title_start_allowed(3, 4, true));
    assert!(!title_start_allowed(3, 4, false));
    assert!(!title_start_allowed(4, 4, true));

    assert_eq!(title_queue_prefix(0), 0);
    assert_eq!(title_queue_prefix(19), 19);
    assert_eq!(title_queue_prefix(20), 20);
    assert_eq!(title_queue_prefix(21), 20);
    assert_eq!(title_queue_prefix(usize::MAX), 20);
}

#[test]
fn title_queue_keeps_original_order_and_duplicates_inside_the_prefix() {
    let mut rows = ["held"; 21];
    rows[3] = "a";
    rows[5] = "b";
    rows[19] = "a";
    rows[20] = "outside";
    assert_eq!(title_queue_indices(&rows, &["held"]), vec![3, 5, 19]);
    assert!(title_queue_indices(&[], &[]).is_empty());
    assert_eq!(title_queue_indices(&["a"], &[]), vec![0]);
    assert!(title_queue_indices(&["held"], &["held"]).is_empty());
}

#[test]
fn title_failure_labels_are_stable_and_content_free() {
    assert_eq!(
        title_failure_label(TitleFailure::InvalidHolder),
        "title work failed: invalid holder"
    );
    assert_eq!(
        title_failure_label(TitleFailure::InconsistentEvidence),
        "title work failed: inconsistent evidence"
    );
    assert_eq!(
        title_failure_label(TitleFailure::GenerationUnavailable),
        "title work failed: generation unavailable"
    );
    assert_eq!(
        title_failure_label(TitleFailure::EffectUnknown),
        "title work failed: provider effect unresolved"
    );
    assert_eq!(
        title_failure_label(TitleFailure::Budget),
        "title work failed: budget refused"
    );
    assert_eq!(
        title_failure_label(TitleFailure::Store),
        "title work failed: store unavailable"
    );
}
