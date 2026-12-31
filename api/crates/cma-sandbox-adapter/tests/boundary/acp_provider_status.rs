use cma_sandbox_adapter::acp_provider_status::provider_status;

#[test]
fn status_parser_keeps_the_exact_decimal_and_opaque_suffix() {
    assert_eq!(
        provider_status(b"unexpected status 045: arbitrary: suffix"),
        Some(45)
    );
    assert_eq!(
        provider_status(b"unexpected status 503 Reason-Phrase:"),
        Some(503)
    );
    assert_eq!(provider_status(b"unexpected status 503 :"), None);
    assert_eq!(provider_status(b"unexpected status 503 -reason:"), None);
    assert_eq!(provider_status(b"unexpected status 503"), None);
    assert_eq!(provider_status(b""), None);

    let within = format!("unexpected status 503 {}:", "a".repeat(105));
    let outside = format!("unexpected status 503 {}:", "a".repeat(106));
    assert_eq!(provider_status(within.as_bytes()), Some(503));
    assert_eq!(provider_status(outside.as_bytes()), None);
}
