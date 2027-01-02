verus! {

pub open spec fn retirement_update_result(
    kind: WriteCheck,
    matched: u64,
    inserted: bool,
    result: Result<(), RetirementWriteRefusal>,
) -> bool {
    match kind {
        WriteCheck::None => result == Ok(()),
        WriteCheck::MatchedOne => if matched == 1 { result == Ok(()) }
            else { result == Err(RetirementWriteRefusal::Conflict) },
        WriteCheck::MatchedOneCommand => if matched == 1 { result == Ok(()) }
            else { result == Err(RetirementWriteRefusal::CommandConflict) },
        WriteCheck::MatchedOneOrUpserted => if matched == 1 || inserted { result == Ok(()) }
            else { result == Err(RetirementWriteRefusal::ActiveProofMissing) },
    }
}

pub open spec fn retirement_write_result(
    write: RetirementWriteOutcome, result: Result<(), RetirementWriteRefusal>,
) -> bool {
    match write.acknowledgement {
        Some((matched, upserted)) => retirement_update_result(write.check, matched, upserted, result),
        None => retirement_update_result(write.check, 0, false, result),
    }
}

pub open spec fn retirement_write_accepted(write: RetirementWriteOutcome) -> bool {
    retirement_write_result(write, Ok(()))
}

pub open spec fn retirement_bulk_result(
    writes: Seq<RetirementWriteOutcome>, result: Result<(), RetirementWriteRefusal>,
) -> bool {
    if writes.len() == 0 {
        result == Ok(())
    } else {
        match result {
            Ok(()) => forall|i: int| 0 <= i < writes.len() ==> #[trigger] retirement_write_accepted(writes[i]),
            Err(error) => exists|first: int| 0 <= first < writes.len()
                && retirement_write_result(#[trigger] writes[first], Err(error))
                && forall|i: int| 0 <= i < first ==> #[trigger] retirement_write_accepted(writes[i]),
        }
    }
}

pub open spec fn bulk_error_precedes(errors: Seq<(usize, i32)>, first: int, other: int) -> bool {
    errors[first].0 < errors[other].0
        || (errors[first].0 == errors[other].0 && first <= other)
}

pub open spec fn retirement_bulk_duplicate_result(
    unknown: bool,
    concern_errors: bool,
    errors: Seq<(usize, i32)>,
    planned: usize,
    duplicate: Option<usize>,
) -> bool {
    if unknown || concern_errors || errors.len() == 0 {
        duplicate.is_none()
    } else {
        exists|first: int| 0 <= first < errors.len()
            && (forall|i: int| 0 <= i < errors.len() ==> #[trigger] bulk_error_precedes(errors, first, i))
            && (if (#[trigger] errors[first]).1 == 11_000 && errors[first].0 < planned {
                duplicate == Some(errors[first].0)
            } else {
                duplicate.is_none()
            })
    }
}

}
