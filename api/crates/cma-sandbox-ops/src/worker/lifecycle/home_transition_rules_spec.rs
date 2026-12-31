use super::image_update_admission::launch_permit_facts;

verus! {
pub open spec fn retained_transition_read_rule(
    stage: TransitionPermitStage,
    expected: ImageLaunchPermit<'_>,
    observed: Confirmed<Option<ImageLaunchPermit<'_>>>,
    result: TransitionPermitResult,
) -> bool {
    match observed {
        Confirmed::Applied(Some(actual)) | Confirmed::Replayed(Some(actual)) => {
            let same_evidence = launch_permit_facts(actual) == launch_permit_facts(expected);
            &&& (result is Authorized <==> same_evidence)
            &&& (result is CustodyLost <==> !same_evidence)
            &&& !(result is MissingAfterReservation)
        }
        Confirmed::Applied(None) | Confirmed::Replayed(None) => {
            &&& (result is MissingAfterReservation <==> stage is Fresh)
            &&& (result is CustodyLost <==> stage is Replay)
        }
        Confirmed::StaleFence | Confirmed::Superseded => result is CustodyLost,
    }
}
}
