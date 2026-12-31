verus! {

pub open spec fn pending_home_activation_result(
    observed: Option<bool>, result: Result<(), PendingHomeReadinessError>,
) -> bool {
    &&& (result == Err(PendingHomeReadinessError::Disabled)) == (observed is None)
    &&& (result == Err(PendingHomeReadinessError::CapacityInactive)) == (observed == Some(false))
    &&& (result == Ok(())) == (observed == Some(true))
}

pub open spec fn pending_home_inspected_indexes_result<T>(
    observed: Result<Option<T>, PendingHomeIndexInspection>, result: Result<T, PendingHomeReadinessError>,
) -> bool {
    &&& observed is Ok && observed->Ok_0 is Some ==> result == Ok(observed->Ok_0->0)
    &&& (result == Err(PendingHomeReadinessError::IndexMissing)) == (observed == Ok(None))
    &&& (result == Err(PendingHomeReadinessError::IndexMismatch))
        == (observed == Err(PendingHomeIndexInspection::DefinitionMismatch))
    &&& (result == Err(PendingHomeReadinessError::Unavailable))
        == (observed == Err(PendingHomeIndexInspection::Unavailable))
}

pub open spec fn pending_home_index_comparison_result<E>(
    compared: Result<usize, E>, result: Result<(), PendingHomeReadinessError>,
) -> bool {
    &&& (result == Ok(())) == (compared == Ok(0usize))
    &&& (result == Err(PendingHomeReadinessError::IndexMissing))
        == (compared is Ok && compared->Ok_0 > 0)
    &&& (result == Err(PendingHomeReadinessError::IndexMismatch)) == (compared is Err)
}
}
