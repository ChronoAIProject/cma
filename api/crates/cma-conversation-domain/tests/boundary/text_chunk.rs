use cma_conversation_domain::text_chunk::{
    chunk_ends_message, chunk_is_published, message_has_evidence,
};

#[test]
fn another_identity_ends_the_message() {
    assert!(chunk_ends_message(1, false));
    assert!(!chunk_ends_message(1, true));
    assert!(!chunk_ends_message(0, false));
    assert!(!chunk_ends_message(0, true));
}

#[test]
fn one_bare_chunk_removes_the_evidence() {
    for held in [false, true] {
        assert!(message_has_evidence(0, held, true));
        assert_eq!(message_has_evidence(1, held, true), held);
        assert!(!message_has_evidence(0, held, false));
        assert!(!message_has_evidence(1, held, false));
    }
}

#[test]
fn text_is_published_from_its_start() {
    for published in [false, true] {
        for incremental in [false, true] {
            let publishes =
                |before, after| chunk_is_published(before, after, published, incremental);
            assert!(!publishes(0, 0));
            assert!(!publishes(2, 2));
            assert_eq!(publishes(0, 1), published || incremental);
            assert_eq!(publishes(1, 2), published);
        }
    }
}
