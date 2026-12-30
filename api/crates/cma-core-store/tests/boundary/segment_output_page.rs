use cma_core_store::segment_output_page::rules::{
    output_page, page_complete, row_budget, row_matches, OutputPage,
};

#[test]
fn page_plans_exact_bounded_prefixes() {
    assert_eq!(output_page(0, 0, 4, 9), OutputPage::Invalid);
    assert_eq!(output_page(0, 5, 4, 9), OutputPage::Invalid);
    assert_eq!(output_page(10, 4, 4, 9), OutputPage::Invalid);
    assert_eq!(output_page(9, 4, 4, 9), OutputPage::Empty);
    assert_eq!(
        output_page(3, 4, 4, 5),
        OutputPage::Read {
            end: 5,
            expected: 2
        }
    );
    assert_eq!(
        output_page(3, 4, 4, 9),
        OutputPage::Read {
            end: 7,
            expected: 4
        }
    );
    assert_eq!(
        output_page(u64::MAX - 1, 4, 4, u64::MAX),
        OutputPage::Read {
            end: u64::MAX,
            expected: 1
        },
    );
}

#[test]
fn row_budget_refuses_excess_rows_bytes_and_overflow() {
    assert_eq!(row_budget(10, 1, 3, 3, 20), None);
    assert_eq!(row_budget(10, 10, 2, 3, 20), Some(20));
    assert_eq!(row_budget(10, 11, 2, 3, 20), None);
    assert_eq!(row_budget(usize::MAX, 1, 2, 3, usize::MAX), None);
}

#[test]
fn certified_row_must_keep_its_ordinal_turn_and_bounded_source() {
    assert!(row_matches(5, 5, 9, 9, 11, 11));
    assert!(!row_matches(4, 5, 9, 9, 11, 11));
    assert!(!row_matches(5, 5, 8, 9, 11, 11));
    assert!(!row_matches(5, 5, 9, 9, 12, 11));
}

#[test]
fn page_requires_exact_rows_connected_transitions_and_required_bookends() {
    assert!(page_complete(3, 3, true, None, None));
    assert!(page_complete(3, 3, true, Some(true), Some(true)));
    assert!(!page_complete(2, 3, true, None, None));
    assert!(!page_complete(3, 3, false, None, None));
    assert!(!page_complete(3, 3, true, Some(false), None));
    assert!(!page_complete(3, 3, true, None, Some(false)));
}
