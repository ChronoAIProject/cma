use cma_sandbox_adapter::native_status::*;
use http::StatusCode;

#[test]
fn reuse_keeps_owner_and_request_identity() {
    assert!(native_status_reuse_allowed(false, false, true));
    assert!(!native_status_reuse_allowed(true, false, true));
    assert!(!native_status_reuse_allowed(false, true, true));
    assert!(!native_status_reuse_allowed(false, false, false));
    assert!(native_status_identity_bound(
        Some("sandbox"),
        Some("digest"),
        "sandbox",
        "digest"
    ));
    assert!(!native_status_identity_bound(
        Some("other"),
        Some("digest"),
        "sandbox",
        "digest"
    ));
    assert!(!native_status_identity_bound(
        Some("sandbox"),
        Some("other"),
        "sandbox",
        "digest"
    ));
    assert!(!native_status_identity_bound(
        None,
        Some("digest"),
        "sandbox",
        "digest"
    ));
    assert!(!native_status_identity_bound(
        Some("sandbox"),
        None,
        "sandbox",
        "digest"
    ));
}

#[test]
fn refused_status_precedes_body_decoding() {
    let bytes = b"not JSON";
    assert!(matches!(
        decode_native_status(StatusCode::SERVICE_UNAVAILABLE, bytes),
        Err(NativeStatusReplyError::Refused)
    ));
    assert!(matches!(
        decode_native_status(StatusCode::OK, bytes),
        Err(NativeStatusReplyError::Invalid)
    ));
}
