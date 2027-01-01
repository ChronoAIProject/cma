use super::*;

#[test]
fn retained_outcome_preserves_retry_actions() {
    for previous in [i64::MIN, -1, 0, 4, 5, 6, i64::MAX - 1] {
        let staged = outcome_write(
            StoredAttempt::Row(Some(previous)),
            Basis::Allocated,
            Outcome::Staged,
        )
        .unwrap();
        assert_eq!(
            (staged.attempts, staged.status, staged.reason, staged.upsert),
            (previous + 1, "staged", None, false)
        );
        assert!(matches!(staged.retry, RetryWrite::Delete));

        let retry = outcome_write(
            StoredAttempt::Row(Some(previous)),
            Basis::Allocated,
            Outcome::Retry("waiting"),
        )
        .unwrap();
        assert_eq!(
            (retry.attempts, retry.status, retry.reason),
            (previous + 1, "pending", Some("waiting"))
        );
        let expected_delay = (60_i64 << (previous + 1).clamp(0, 6)).min(3600);
        assert!(
            matches!(retry.retry, RetryWrite::Schedule { delay_seconds } if delay_seconds == expected_delay)
        );
    }
    let held = outcome_write(
        StoredAttempt::NoRow,
        Basis::Measured,
        Outcome::Held("unavailable"),
    )
    .unwrap();
    assert_eq!(
        (held.attempts, held.status, held.reason, held.upsert),
        (1, "held", Some("unavailable"), true)
    );
    assert!(matches!(held.retry, RetryWrite::Leave));
    let malformed = outcome_write(
        StoredAttempt::Row(None),
        Basis::Allocated,
        Outcome::Held("other"),
    )
    .unwrap();
    assert_eq!((malformed.attempts, malformed.upsert), (1, false));
    assert!(outcome_write(
        StoredAttempt::Row(Some(i64::MAX)),
        Basis::Measured,
        Outcome::Staged
    )
    .is_none());
}
