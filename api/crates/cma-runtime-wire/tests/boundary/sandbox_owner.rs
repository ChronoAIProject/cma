use cma_runtime_wire::has_non_whitespace;

#[test]
fn nonblank_text_uses_unicode_whitespace() {
    assert!(!has_non_whitespace(""));
    assert!(!has_non_whitespace(" \t\u{2003}"));
    assert!(has_non_whitespace(" é "));
    assert!(has_non_whitespace("\u{200b}"));
}
