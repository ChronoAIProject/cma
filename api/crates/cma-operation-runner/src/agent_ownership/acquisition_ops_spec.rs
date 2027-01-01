verus! {

pub open spec fn owner_write_match_result(count: u64, result: bool) -> bool {
    result <==> count == 1
}

pub open spec fn renewed_owner_row_result<T>(
    row: Option<T>, result: Result<T, OwnershipError>,
) -> bool {
    match row {
        Some(value) => result == Ok(value),
        None => result matches Err(OwnershipError::Stale),
    }
}

pub open spec fn acquisition_cas_result(
    observation: AcquisitionCasObservation, result: AcquisitionCasOutcome,
) -> bool {
    let conflict = observation matches AcquisitionCasObservation::StatementError(code) && code == 112;
    &&& (result is Applied <==> observation is Applied)
    &&& (result is StaleFence <==> observation is Miss)
    &&& (result is WriteConflict <==> conflict)
    &&& (result is Unknown <==> observation is Uncertain)
    &&& (result is Other <==> (observation is Other
        || (observation is StatementError && !conflict)))
}

}
