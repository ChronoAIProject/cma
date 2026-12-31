use cma_sandbox_domain::binding::reprovision::{bounded_id, unix_seconds};

#[test]
fn preparation_identifier_keeps_the_policy_alphabet_and_byte_limit() {
    assert!(bounded_id("Az09_-:."));
    assert!(bounded_id(&"Z".repeat(512)));
    for value in ["", "a/", "a ", "界", "\0"] {
        assert!(!bounded_id(value));
    }
    assert!(!bounded_id(&"Z".repeat(513)));
}

#[test]
fn preparation_timestamp_uses_exact_signed_utc_seconds() {
    assert_eq!(unix_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_seconds("9999-12-31T23:59:59Z"), Some(253402300799));
    for value in [
        "",
        "1969-12-31T23:59:59Z",
        "2026-02-29T23:59:59Z",
        "2026-12-31T23:59:59+00:00",
    ] {
        assert_eq!(unix_seconds(value), None);
    }
}
