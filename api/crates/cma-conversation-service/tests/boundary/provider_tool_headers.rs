use cma_conversation_service::provider_tool_policy::provider_response_headers_reflect;

#[test]
fn every_response_header_name_and_value_is_examined() {
    let safe: &[u8] = b"safe";
    let reflected: &[u8] = b"contains-marker-text";
    assert!(provider_response_headers_reflect(&[(safe, safe), (reflected, safe)], b"marker"));
    assert!(provider_response_headers_reflect(&[(safe, safe), (safe, reflected)], b"marker"));
    assert!(provider_response_headers_reflect(&[(safe, reflected), (safe, safe)], b"marker"));
    assert!(!provider_response_headers_reflect(&[(safe, safe), (safe, safe)], b"marker"));
    assert!(!provider_response_headers_reflect(&[(safe, reflected)], b""));
    assert!(!provider_response_headers_reflect(&[], b"marker"));
}
