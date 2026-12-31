use cma_sandbox_adapter::{
    hosted_provider_history::{read_history, HistoryReadFailure},
    provider_history_policy::{
        history_agent_allowed, history_chunk_fits, history_declared_body_fits,
        history_failure_reason, history_http_status, history_io_reason,
        history_uses_native_transport, HistoryFailure, HISTORY_TIMEOUT, MAX_HISTORY_BYTES,
    },
};

#[test]
fn history_agent_paths_keep_the_original_grammar() {
    for input in ["a", ".a", "a.", "...", "a-b_09", &"a".repeat(64)] {
        assert!(history_agent_allowed(input.as_bytes()), "{input}");
    }
    for input in ["", ".", "..", "a/b", "t%2f", "a b", "é", &"a".repeat(65)] {
        assert!(!history_agent_allowed(input.as_bytes()), "{input}");
    }
}

#[test]
fn history_routes_and_diagnostics_keep_the_original_cases() {
    use HistoryFailure::*;

    assert!(history_uses_native_transport(Some(&"binding")));
    assert!(!history_uses_native_transport(None::<&&str>));
    for (status, expected) in [
        (199, Some(UpstreamServer)),
        (200, None),
        (299, None),
        (300, Some(UpstreamRedirect)),
        (399, Some(UpstreamRedirect)),
        (400, Some(UpstreamClient)),
        (499, Some(UpstreamClient)),
        (500, Some(UpstreamServer)),
    ] {
        assert_eq!(history_http_status(status), expected);
    }
    assert_eq!(history_failure_reason(Timeout, false, false), Timeout);
    assert_eq!(history_failure_reason(Timeout, false, true), Unsupported);
    assert_eq!(history_failure_reason(Timeout, true, false), Capacity);
    assert_eq!(history_failure_reason(Timeout, true, true), Capacity);
    assert_eq!(
        history_io_reason(false, TransportUnavailable),
        TransportUnavailable
    );
    assert_eq!(history_io_reason(false, BodyUnavailable), BodyUnavailable);
    assert_eq!(history_io_reason(true, BodyUnavailable), Timeout);
}

#[test]
fn history_body_bounds_keep_exact_equality() {
    assert_eq!(MAX_HISTORY_BYTES, 67_108_864);
    assert_eq!(HISTORY_TIMEOUT.as_secs(), 120);
    assert!(history_declared_body_fits(None));
    assert!(history_declared_body_fits(Some(67_108_864)));
    assert!(!history_declared_body_fits(Some(67_108_865)));
    assert!(history_chunk_fits(67_108_863, 1));
    assert!(history_chunk_fits(67_108_864, 0));
    assert!(!history_chunk_fits(67_108_864, 1));
    assert!(!history_chunk_fits(usize::MAX, 1));
}

#[tokio::test]
async fn history_response_preserves_status_and_the_original_bytes() {
    let bytes = b"{\"event\":1}\n{\"event\":2}\n".to_vec();
    let success = http::Response::builder()
        .status(200)
        .body(bytes.clone())
        .unwrap();
    assert_eq!(read_history(success.into()).await, Ok(bytes.clone()));

    let redirect = http::Response::builder().status(303).body(bytes).unwrap();
    assert_eq!(
        read_history(redirect.into()).await,
        Err(HistoryReadFailure::Status(HistoryFailure::UpstreamRedirect))
    );
}
