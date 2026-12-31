verus! {

pub open spec fn cas_acquisition_outcome_result(outcome: AcquisitionCasOutcome, result: CasOutcome) -> bool {
    &&& (result is Applied <==> outcome is Applied)
    &&& (result is StaleFence <==> outcome is StaleFence)
    &&& (result is WriteConflict <==> outcome is WriteConflict)
    &&& (result is Unknown <==> outcome is Unknown)
    &&& (result is Other <==> outcome is Other)
}

}
