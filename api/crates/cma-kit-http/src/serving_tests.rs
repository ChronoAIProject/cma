use super::*;

#[test]
fn retirement_jitter_stays_within_ten_percent() {
    let age = Duration::from_secs(300);
    let ages: Vec<_> = (0..22)
        .map(|accepted| jittered(age, crate::rules::accept_ordinal(accepted).1))
        .collect();
    assert!(ages
        .iter()
        .all(|value| *value >= age && *value <= age.mul_f64(1.1)));
    assert!(ages.iter().any(|value| *value > age));
    assert_eq!(ages[0], Duration::from_secs(303));
    assert_eq!(ages[9], Duration::from_secs(330));
    assert_eq!(ages[10], age);
    assert_eq!(crate::rules::accept_ordinal(u64::MAX), (0, 0));
    assert_eq!(
        jittered(Duration::from_nanos(5), 10),
        Duration::from_nanos(5)
    );
    assert_eq!(
        jittered(Duration::from_nanos(15), 10),
        Duration::from_nanos(17)
    );
    assert_eq!(jittered(Duration::MAX, 10), Duration::MAX);
}

#[test]
fn only_transient_connection_errors_skip_backoff() {
    use std::io::{Error, ErrorKind};
    for retry in [
        ErrorKind::ConnectionRefused,
        ErrorKind::ConnectionAborted,
        ErrorKind::ConnectionReset,
    ] {
        assert!(connection_error(&Error::from(retry)));
    }
    for backoff in [
        ErrorKind::Other,
        ErrorKind::BrokenPipe,
        ErrorKind::Interrupted,
        ErrorKind::PermissionDenied,
        ErrorKind::TimedOut,
        ErrorKind::WouldBlock,
    ] {
        assert!(!connection_error(&Error::from(backoff)));
    }
}
