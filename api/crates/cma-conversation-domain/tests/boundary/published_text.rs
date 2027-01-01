use cma_conversation_domain::published_text::published_text;

#[test]
fn text_is_released_only_after_publication() {
    assert_eq!(published_text(true, "answer"), Some("answer"));
    assert_eq!(published_text(true, ""), Some(""));
    assert_eq!(published_text(false, "answer"), None);
}
