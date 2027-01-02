use cma_sandbox_domain::credential_endpoint::valid_binding_tool_endpoint;

#[test]
fn binding_endpoint_rejects_unicode_whitespace_and_late_control() {
    assert!(valid_binding_tool_endpoint(None));
    assert!(valid_binding_tool_endpoint(Some(
        "https://example.invalid/日本"
    )));
    assert!(!valid_binding_tool_endpoint(Some("")));
    assert!(valid_binding_tool_endpoint(Some(&"é".repeat(2048))));
    assert!(!valid_binding_tool_endpoint(Some(&"é".repeat(2049))));
    assert!(!valid_binding_tool_endpoint(Some("path/a\u{2003}b")));
    assert!(!valid_binding_tool_endpoint(Some("path/printable\u{1}")));
    assert!(!valid_binding_tool_endpoint(Some("path/printable\u{85}")));
}
