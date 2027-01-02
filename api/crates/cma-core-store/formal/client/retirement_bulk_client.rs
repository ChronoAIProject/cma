use cma_core_store::retirement_bulk_rules::*;
use vstd::prelude::*;

verus! {

pub fn update_acknowledgement(matched: u64, upserted: bool) {
    let ignored = check_retirement_update(WriteCheck::None, matched, upserted);
    let matched_one = check_retirement_update(WriteCheck::MatchedOne, matched, upserted);
    let command = check_retirement_update(WriteCheck::MatchedOneCommand, matched, upserted);
    let active = check_retirement_update(WriteCheck::MatchedOneOrUpserted, matched, upserted);
    let no_command = check_retirement_update(WriteCheck::MatchedOneCommand, 0, true);
    let ghost exact = ignored == Ok(())
        && (if matched == 1 { matched_one == Ok(()) && command == Ok(()) } else {
            matched_one == Err(RetirementWriteRefusal::Conflict)
                && command == Err(RetirementWriteRefusal::CommandConflict)
        })
        && (if matched == 1 || upserted { active == Ok(()) } else {
            active == Err(RetirementWriteRefusal::ActiveProofMissing)
        })
        && no_command == Err(RetirementWriteRefusal::CommandConflict);
    assert(exact); // checks retirement_update_result with retirement_bulk_client::update_acknowledgement in retirement_bulk::exact_acknowledgement_for_each_write_kind
}

proof fn same_first_refusal(
    writes: Seq<RetirementWriteOutcome>,
    received: Result<(), RetirementWriteRefusal>,
    at: int,
    wanted: RetirementWriteRefusal,
)
    requires
        0 <= at < writes.len(),
        retirement_bulk_result(writes, received),
        retirement_write_result(writes[at], Err(wanted)),
        forall|i: int| 0 <= i < at ==> #[trigger] retirement_write_accepted(writes[i]),
    ensures received == Err(wanted),
{
    assert(!retirement_write_accepted(writes[at]));
    if let Err(actual) = received {
        let first = choose|first: int| 0 <= first < writes.len()
            && retirement_write_result(#[trigger] writes[first], Err(actual))
            && (forall|i: int| 0 <= i < first ==> #[trigger] retirement_write_accepted(writes[i]));
        if first < at {
            assert(retirement_write_accepted(writes[first]));
        } else if at < first {
            assert(retirement_write_accepted(writes[at]));
        }
    }
}

pub fn bulk_first_refusal() {
    let ok = RetirementWriteOutcome { check: WriteCheck::MatchedOne, acknowledgement: Some((1, false)), };
    let command = RetirementWriteOutcome { check: WriteCheck::MatchedOneCommand, acknowledgement: Some((0, true)), };
    let active = RetirementWriteOutcome { check: WriteCheck::MatchedOneOrUpserted, acknowledgement: None, };
    let one = &[ok, command, active];
    let two = &[ok, active, command];
    let command_first = check_retirement_bulk(one);
    let active_first = check_retirement_bulk(two);
    let empty_writes: &[RetirementWriteOutcome] = &[];
    let empty = check_retirement_bulk(empty_writes);
    proof {
        same_first_refusal(one@, command_first, 1, RetirementWriteRefusal::CommandConflict);
        same_first_refusal(two@, active_first, 1, RetirementWriteRefusal::ActiveProofMissing);
    }
    let ghost exact = empty == Ok(())
        && command_first == Err(RetirementWriteRefusal::CommandConflict)
        && active_first == Err(RetirementWriteRefusal::ActiveProofMissing);
    assert(exact); // checks retirement_bulk_result with retirement_bulk_client::bulk_first_refusal in retirement_bulk::bulk_refuses_at_the_first_bad_planned_index
}

proof fn earliest_write_error(
    errors: Seq<(usize, i32)>,
    planned: usize,
    result: Option<usize>,
    expected: int,
)
    requires
        retirement_bulk_duplicate_result(false, false, errors, planned, result),
        0 <= expected < errors.len(),
        forall|i: int| 0 <= i < errors.len() ==> #[trigger] bulk_error_precedes(errors, expected, i),
    ensures
        result == if errors[expected].1 == 11_000 && errors[expected].0 < planned {
            Some(errors[expected].0)
        } else { None },
{
    let first = choose|first: int| 0 <= first < errors.len()
        && (forall|i: int| 0 <= i < errors.len() ==> #[trigger] bulk_error_precedes(errors, first, i))
        && (if (#[trigger] errors[first]).1 == 11_000 && errors[first].0 < planned {
            result == Some(errors[first].0)
        } else {
            result.is_none()
        });
    assert(bulk_error_precedes(errors, first, expected));
    assert(bulk_error_precedes(errors, expected, first));
}

pub fn bulk_error_precedence() {
    let later_duplicate = &[(2, 11_000), (1, 6)];
    let first_duplicate = &[(2, 6), (1, 11_000)];
    let out_of_bounds = &[(3, 11_000)];
    let tied_index = &[(1, 6), (1, 11_000)];
    let earlier_nonduplicate = retirement_bulk_duplicate(false, false, later_duplicate, 3);
    let earlier_duplicate = retirement_bulk_duplicate(false, false, first_duplicate, 3);
    let uncertain = retirement_bulk_duplicate(true, false, &[(1, 11_000)], 3);
    let concern = retirement_bulk_duplicate(false, true, &[(1, 11_000)], 3);
    let outside = retirement_bulk_duplicate(false, false, out_of_bounds, 3);
    let tied = retirement_bulk_duplicate(false, false, tied_index, 3);
    let empty = retirement_bulk_duplicate(false, false, &[], 3);
    proof {
        earliest_write_error(later_duplicate@, 3, earlier_nonduplicate, 1);
        earliest_write_error(first_duplicate@, 3, earlier_duplicate, 1);
        earliest_write_error(out_of_bounds@, 3, outside, 0);
        earliest_write_error(tied_index@, 3, tied, 0);
    }
    let ghost exact = earlier_nonduplicate.is_none() && earlier_duplicate == Some(1)
        && uncertain.is_none() && concern.is_none() && outside.is_none() && tied.is_none() && empty.is_none();
    assert(exact); // checks retirement_bulk_duplicate_result with retirement_bulk_client::bulk_error_precedence in retirement_bulk::only_the_first_definite_in_bounds_duplicate_can_classify
}

}
