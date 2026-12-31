use cma_documents::{
    deliverable_read_target::{
        deliverable_file_read_limit, deliverable_receipt_path_agrees, deliverable_revision_cursor,
        deliverable_revision_index,
    },
    document_artifacts::DocumentRevision,
};

fn revision(number: u64, title: &str) -> DocumentRevision {
    DocumentRevision {
        revision: number,
        title: title.into(),
        sha256: String::new(),
        size_bytes: 0,
        created_at: String::new(),
        author_subject: String::new(),
    }
}

#[test]
fn deliverable_document_reads_bind_exact_revision_and_cursor() {
    assert_eq!(deliverable_revision_cursor(0), None);
    assert_eq!(deliverable_revision_cursor(1), Some(0));
    assert_eq!(deliverable_revision_cursor(u64::MAX), Some(u64::MAX - 1));

    let rows = [
        revision(1, "earlier"),
        revision(4, "matching"),
        revision(4, "later duplicate"),
    ];
    assert_eq!(deliverable_revision_index(&rows, 4), Some(1));
    assert_eq!(deliverable_revision_index(&rows, 2), None);
    assert_eq!(deliverable_revision_index(&[], 1), None);
}

#[test]
fn deliverable_live_reads_bind_path_and_ceiling() {
    assert_eq!(deliverable_file_read_limit(0), 1);
    assert_eq!(deliverable_file_read_limit(1), 1);
    assert_eq!(deliverable_file_read_limit(8), 8);
    assert_eq!(deliverable_file_read_limit(u64::MAX), u64::MAX);
    assert!(deliverable_receipt_path_agrees("cma/a", "cma/a"));
    assert!(!deliverable_receipt_path_agrees("cma/a", "cma/b"));
    assert!(!deliverable_receipt_path_agrees("cma/a", "./cma/a"));
}
