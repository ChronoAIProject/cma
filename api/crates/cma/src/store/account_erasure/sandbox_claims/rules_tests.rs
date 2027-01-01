use super::rules::*;

#[test]
fn a_row_holds_by_its_ledger_or_its_archive() {
    for (ledger, archive, expected, reads) in [
        (Ok(true), true, Ok(true), 0),
        (Ok(true), false, Ok(true), 0),
        (Ok(false), true, Ok(true), 1),
        (Ok(false), false, Ok(false), 1),
        (Err("unreadable"), true, Err("unreadable"), 0),
    ] {
        let mut read = 0;
        let held = row_holds(
            || ledger,
            || {
                read += 1;
                archive
            },
        );
        assert_eq!((held, read), (expected, reads));
    }
}

#[test]
fn claims_check_allocations_only_for_free_rows() {
    use ClaimRowAction::{Claim, Hold, ReadAllocations};

    assert!(matches!(claim_row_action(false, None), ReadAllocations));
    assert!(matches!(claim_row_action(false, Some(false)), Claim));
    assert!(matches!(claim_row_action(false, Some(true)), Hold));
    for allocations in [None, Some(false), Some(true)] {
        assert!(matches!(claim_row_action(true, allocations), Hold));
    }
}
