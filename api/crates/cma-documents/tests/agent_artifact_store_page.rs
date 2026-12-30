use cma_documents::agent_artifact_store_page::{artifact_store_page, artifact_store_row_matches};

#[test]
fn storage_page_carries_the_original_cursor_and_lookahead() {
    let first = artifact_store_page(1, None);
    assert_eq!((first.take, first.cursor), (2, None));
    let last = artifact_store_page(50, Some("art_a"));
    assert_eq!((last.take, last.cursor), (51, Some("art_a")));
    let maximum = artifact_store_page(u16::MAX, Some("art_z"));
    assert_eq!((maximum.take, maximum.cursor), (65536, Some("art_z")));
}

#[test]
fn storage_page_excludes_other_bindings_and_repeated_cursors() {
    assert!(artifact_store_row_matches(true, "art_b", None));
    assert!(artifact_store_row_matches(true, "art_b", Some("art_a")));
    assert!(!artifact_store_row_matches(true, "art_a", Some("art_b")));
    assert!(!artifact_store_row_matches(true, "art_a", Some("art_a")));
    assert!(!artifact_store_row_matches(false, "art_b", Some("art_a")));
    assert!(!artifact_store_row_matches(false, "art_b", None));
}
