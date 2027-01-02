use cma_usage::report_view_finish_rules::{
    signed_count, view_finish, view_finish_ack, view_finish_counts, view_finish_lifetime,
    view_previous_retirement,
};

#[test]
fn keeps_retained_publication_authority() {
    assert_eq!(signed_count(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(signed_count(i64::MAX as u64 + 1), None);
    assert!(view_finish_counts(3, 3, 9, Some(3), Some(9)));
    assert!(!view_finish_counts(3, 3, 8, Some(3), Some(8)));
    assert!(!view_finish_counts(3, 3, 9, None, Some(9)));
    assert!(!view_finish_counts(4, 3, 9, Some(3), Some(9)));
    assert!(!view_finish_counts(3, 3, 9, Some(3), Some(10)));

    assert!(view_finish_lifetime(100, 100, 99));
    assert!(!view_finish_lifetime(100, 100, 100));
    assert!(!view_finish_lifetime(101, 100, 99));

    let ready = view_finish("view-key", 7, "umr_replacement", 19, 100, 200, true);
    assert_eq!(
        (ready.key, ready.revision, ready.report),
        ("view-key", 7, "umr_replacement")
    );
    assert_eq!(
        (ready.generation, ready.generated_at, ready.expiry),
        (19, 100, 200)
    );
    assert_eq!(
        (ready.state, ready.retire_after, ready.publish_latest),
        ("view_ready", 200, true)
    );

    let failed = view_finish("view-key", 7, "umr_replacement", 19, 100, 200, false);
    assert_eq!(
        (failed.state, failed.retire_after, failed.publish_latest),
        ("view_failed", 100, false)
    );

    assert!(view_finish_ack(1));
    assert!(!view_finish_ack(0));
    assert!(!view_finish_ack(2));
    assert_eq!(view_previous_retirement(100), Some(130));
    assert_eq!(view_previous_retirement(u64::MAX), None);
}
