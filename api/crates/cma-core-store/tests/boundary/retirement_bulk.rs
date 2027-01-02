use cma_core_store::retirement_bulk_rules::*;

#[test]
fn exact_acknowledgement_for_each_write_kind() {
    use RetirementWriteRefusal as Refusal;
    assert_eq!(check_retirement_update(WriteCheck::None, 0, false), Ok(()));
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOne, 0, true),
        Err(Refusal::Conflict)
    );
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOne, 2, false),
        Err(Refusal::Conflict)
    );
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOne, 1, false),
        Ok(())
    );
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOneCommand, 0, true),
        Err(Refusal::CommandConflict)
    );
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOneCommand, 1, false),
        Ok(())
    );
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOneOrUpserted, 0, false),
        Err(Refusal::ActiveProofMissing)
    );
    assert_eq!(
        check_retirement_update(WriteCheck::MatchedOneOrUpserted, 0, true),
        Ok(())
    );
}

#[test]
fn bulk_refuses_at_the_first_bad_planned_index() {
    let ok = RetirementWriteOutcome {
        check: WriteCheck::MatchedOne,
        acknowledgement: Some((1, false)),
    };
    let command = RetirementWriteOutcome {
        check: WriteCheck::MatchedOneCommand,
        acknowledgement: Some((0, true)),
    };
    let active = RetirementWriteOutcome {
        check: WriteCheck::MatchedOneOrUpserted,
        acknowledgement: None,
    };
    assert_eq!(check_retirement_bulk(&[]), Ok(()));
    assert_eq!(check_retirement_bulk(&[ok, ok]), Ok(()));
    assert_eq!(
        check_retirement_bulk(&[ok, command, active]),
        Err(RetirementWriteRefusal::CommandConflict)
    );
    assert_eq!(
        check_retirement_bulk(&[ok, active, command]),
        Err(RetirementWriteRefusal::ActiveProofMissing)
    );
}

#[test]
fn only_the_first_definite_in_bounds_duplicate_can_classify() {
    assert_eq!(
        retirement_bulk_duplicate(false, false, &[(2, 11_000), (1, 6)], 3),
        None
    );
    assert_eq!(
        retirement_bulk_duplicate(false, false, &[(2, 6), (1, 11_000)], 3),
        Some(1)
    );
    assert_eq!(
        retirement_bulk_duplicate(true, false, &[(1, 11_000)], 3),
        None
    );
    assert_eq!(
        retirement_bulk_duplicate(false, true, &[(1, 11_000)], 3),
        None
    );
    assert_eq!(
        retirement_bulk_duplicate(false, false, &[(3, 11_000)], 3),
        None
    );
    assert_eq!(
        retirement_bulk_duplicate(false, false, &[(1, 6), (1, 11_000)], 3),
        None
    );
    assert_eq!(retirement_bulk_duplicate(false, false, &[], 3), None);
}
