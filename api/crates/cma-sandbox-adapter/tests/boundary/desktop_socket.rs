use cma_sandbox_adapter::desktop_socket::{desktop_request, DesktopSocketError};
use url::Url;

#[test]
fn request_keeps_the_original_sensitive_token() {
    let endpoint = Url::parse("wss://runtime.example/desktop").unwrap();
    let request = desktop_request(&endpoint, "x-runtime-test", "fixture-token").unwrap();
    assert_eq!(request.uri(), endpoint.as_str());
    let token = &request.headers()["x-runtime-test"];
    assert_eq!(token, "fixture-token");
    assert!(token.is_sensitive());
    assert_eq!(
        desktop_request(&endpoint, "x-runtime-test", "bad\nvalue").unwrap_err(),
        DesktopSocketError::InvalidToken,
    );
    let invalid = Url::parse("file:///desktop").unwrap();
    assert_eq!(
        desktop_request(&invalid, "x-runtime-test", "bad\nvalue").unwrap_err(),
        DesktopSocketError::InvalidRequest,
    );
}
