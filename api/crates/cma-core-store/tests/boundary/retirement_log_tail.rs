use cma_core_store::sandbox_storage::retirement_log_tail::rules::*;

#[test]
fn retained_tail_row_count_follows_the_head() {
    assert_eq!(retirement_tail_read(0, 0), TailRead::Empty);
    assert_eq!(retirement_tail_read(0, 1), TailRead::Refuse);
    assert_eq!(retirement_tail_read(9, 1), TailRead::Single);
    assert_eq!(retirement_tail_read(9, 0), TailRead::Refuse);
    assert_eq!(retirement_tail_read(9, 2), TailRead::Refuse);
}

#[test]
fn tail_digest_requires_every_original_byte() {
    let original = [1; 32];
    let mut different = original;
    different[31] = 2;
    assert!(retirement_tail_digest(&original, &original));
    assert!(!retirement_tail_digest(&original, &different));
}

#[test]
fn tail_requires_both_bson_mirrors() {
    assert!(retirement_tail_header(
        Some("agt-fixture:9"),
        Some("agt-fixture"),
        "agt-fixture:9",
        "agt-fixture"
    ));
    assert!(!retirement_tail_header(
        Some("agt-fixture:9"),
        None,
        "agt-fixture:9",
        "agt-fixture"
    ));
    assert!(!retirement_tail_header(
        Some("agt-fixture:10"),
        Some("agt-fixture"),
        "agt-fixture:9",
        "agt-fixture"
    ));
}

#[test]
fn decoded_tail_requires_the_live_sequence() {
    assert!(retirement_tail_entry("agt-fixture", 9, "agt-fixture", 9));
    assert!(!retirement_tail_entry("agt-fixture", 8, "agt-fixture", 9));
    assert!(!retirement_tail_entry("other", 9, "agt-fixture", 9));
}

#[test]
fn appended_entry_has_the_exact_next_sequence() {
    assert!(retirement_append_entry(
        "agt-fixture",
        "agt-fixture",
        9,
        1,
        11
    ));
    assert!(!retirement_append_entry(
        "agt-fixture",
        "agt-fixture",
        9,
        1,
        12
    ));
    assert!(!retirement_append_entry(
        "agt-fixture",
        "agt-fixture",
        u64::MAX,
        0,
        0
    ));
}

#[test]
fn bson_document_and_pending_bytes_have_exact_bounds() {
    assert_eq!(retirement_append_bytes(32, 16_777_216), Some(16_777_248));
    assert_eq!(retirement_append_bytes(32, 16_777_217), None);
    assert_eq!(retirement_append_bytes(usize::MAX, 1), None);
}

#[test]
fn sequence_capacity_and_checkpoint_refusals_are_ordered() {
    assert_eq!(
        retirement_append_totals(8, 1, 100, 15, 9, 115, 9),
        Ok(AppendTotals {
            head: 9,
            bytes: 115
        })
    );
    assert_eq!(
        retirement_append_totals(u64::MAX, 1, usize::MAX, 1, 9, 115, 0),
        Err(AppendRefusal::Sequence)
    );
    assert_eq!(
        retirement_append_totals(8, 2, 100, 15, 9, 115, 0),
        Err(AppendRefusal::Capacity)
    );
    assert_eq!(
        retirement_append_totals(8, 1, 100, 16, 9, 115, 0),
        Err(AppendRefusal::Capacity)
    );
    assert_eq!(
        retirement_append_totals(8, 1, 100, 15, 9, 115, 0),
        Err(AppendRefusal::Checkpoint)
    );
}
