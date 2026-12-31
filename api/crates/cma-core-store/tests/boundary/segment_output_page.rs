use cma_core_store::segment_output_page::rules::{
    observed_page_complete, output_cursor, output_page, output_row, page_bookends, page_complete,
    row_budget, row_matches, totals_match, OutputCursor, OutputPage, OutputRow, OutputTransition,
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

#[test]
fn required_totals_compare_every_counter() {
    let actual = [4, 2, 1, 1, 1, 4, 1, 16];
    assert!(totals_match(Some(actual), actual));
    assert!(!totals_match(None, [0; 8]));
    for field in 0..actual.len() {
        let mut changed = actual;
        changed[field] += 1;
        assert!(!totals_match(Some(changed), actual), "counter {field}");
    }
}

#[test]
fn only_initial_and_terminal_pages_require_their_bookends() {
    let initial = [0; 8];
    let captured = [4, 2, 1, 1, 1, 4, 1, 16];
    let wrong_tail = page_bookends(3, 8, 8, None, None, captured);
    assert_eq!(wrong_tail, (None, Some(false)));
    assert!(!page_complete(5, 5, true, wrong_tail.0, wrong_tail.1));
    assert_eq!(
        page_bookends(3, 7, 8, Some(captured), Some(initial), captured),
        (None, None)
    );
    assert_eq!(
        page_bookends(0, 1, 8, Some(captured), Some(initial), captured),
        (Some(false), None)
    );
    assert_eq!(
        page_bookends(0, 1, 8, None, Some(captured), captured),
        (Some(false), None)
    );
    assert_eq!(
        page_bookends(0, 8, 8, Some(initial), Some(captured), captured),
        (Some(true), Some(true))
    );
    assert_eq!(
        page_bookends(0, 8, 8, Some(initial), Some(initial), captured),
        (Some(true), Some(false))
    );
}

#[test]
fn observed_page_checks_neighbors_in_cursor_order() {
    let first = OutputTransition {
        before: [0; 8],
        after: [1; 8],
    };
    let next = OutputTransition {
        before: [1; 8],
        after: [2; 8],
    };
    let last = OutputTransition {
        before: [2; 8],
        after: [3; 8],
    };
    assert!(observed_page_complete(
        &[first, next, last],
        3,
        0,
        3,
        3,
        [3; 8]
    ));
    assert!(!observed_page_complete(&[first, last], 2, 0, 2, 2, [3; 8]));
    assert!(!observed_page_complete(&[next, first], 2, 1, 3, 5, [3; 8]));
    assert!(!observed_page_complete(&[first, next], 3, 0, 3, 3, [2; 8]));
    assert!(!observed_page_complete(&[first, next], 2, 0, 2, 2, [3; 8]));
    assert!(!observed_page_complete(&[next, last], 2, 0, 2, 4, [3; 8]));
    assert!(observed_page_complete(&[next, last], 2, 1, 3, 4, [1; 8]));
}

#[test]
fn cursor_probes_one_extra_row_with_the_requested_batch() {
    let OutputCursor::Read(plan) = output_cursor(6, 8, 8, 8) else {
        panic!("two remaining rows require a cursor");
    };
    assert_eq!((plan.first, plan.exclusive, plan.end), (6, 8, 8));
    assert_eq!((plan.expected, plan.row_limit, plan.batch_size), (2, 3, 9));
    assert_eq!(output_cursor(8, 9, 8, 8), OutputCursor::Invalid);
    assert_eq!(output_cursor(8, 8, 8, 8), OutputCursor::Empty);
    let OutputCursor::Read(full) = output_cursor(0, u16::MAX, u16::MAX, u64::MAX) else {
        panic!("the maximum page size remains representable");
    };
    assert_eq!((full.row_limit, full.batch_size), (65_536, 65_536));
}

#[test]
fn an_admitted_row_takes_the_next_ordinal() {
    assert_eq!(
        output_row(7, 0, 5, 0, 3, 20),
        Some(OutputRow {
            bytes: 5,
            ordinal: 7
        })
    );
    assert_eq!(
        output_row(7, 10, 10, 2, 3, 20),
        Some(OutputRow {
            bytes: 20,
            ordinal: 9
        })
    );
    assert_eq!(output_row(7, 10, 11, 2, 3, 20), None);
    assert_eq!(output_row(7, 10, 5, 3, 3, 20), None);
    assert_eq!(output_row(u64::MAX, 10, 5, 1, 3, 20), None);
}
