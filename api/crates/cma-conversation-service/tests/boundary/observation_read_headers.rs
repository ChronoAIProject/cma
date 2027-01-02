use cma_conversation_service::observation_admission::visible_read_headers;

#[test]
fn read_headers_keep_duplicate_public_fields_and_omit_internal_fields() {
    let headers: [(&str, &[u8]); 4] = [
        ("warning", b"first"),
        ("proxy-authorization", b"private"),
        ("warning", b"second"),
        ("x-cma-read-admission", b"1"),
    ];
    assert_eq!(
        visible_read_headers(&headers),
        vec![("warning", b"first".as_slice()), ("warning", b"second".as_slice())],
    );
    assert!(visible_read_headers(&[]).is_empty());
}
