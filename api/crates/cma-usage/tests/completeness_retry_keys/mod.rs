use cma_usage::retry_keys::{decoded_minute, retry_due_at, retry_stem_end, signed_minute};

#[test]
fn keeps_stored_minute_and_prefix_boundaries() {
    for (prefix, expected) in [
        ("abc/stream/", "abc/stream"),
        ("abc/中文///", "abc/中文"),
        ("abc////", "abc"),
        ("////", ""),
        ("abc", "abc"),
        ("", ""),
    ] {
        assert_eq!(&prefix[..retry_stem_end(prefix.as_bytes())], expected);
    }
    assert_eq!(signed_minute(0), Some(0));
    assert_eq!(signed_minute(i64::MAX as u64), Some(i64::MAX));
    assert_eq!(signed_minute(i64::MAX as u64 + 1), None);
    assert_eq!(decoded_minute(Some(i64::MAX)), Some(i64::MAX as u64));
    assert_eq!(decoded_minute(Some(0)), Some(0));
    assert_eq!(decoded_minute(Some(-1)), None);
    assert_eq!(decoded_minute(None), None);
}

#[test]
fn applies_the_retry_delay_in_milliseconds() {
    assert_eq!(retry_due_at(1000, 60), (61_000, false));
    assert_eq!(retry_due_at(0, 3600), (3_600_000, false));
    assert_eq!(retry_due_at(i64::MAX - 60_000, 60), (i64::MAX, false));
    assert_eq!(retry_due_at(i64::MAX - 59_999, 60), (i64::MIN, true));
}
