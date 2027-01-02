use super::ImageUpdateLaunchRead;

verus! {

pub open spec fn prior_launch_evidence_result<Permit>(
    launch: &Confirmed<Option<Permit>>,
    evidence: ImageUpdateLaunchRead,
) -> bool {
    &&& (evidence is Applied <==> launch is Applied)
    &&& (evidence is StaleFence <==> launch is StaleFence)
    &&& (evidence is Superseded <==> launch is Superseded)
    &&& (evidence matches ImageUpdateLaunchRead::Replayed { permit_present } ==>
        launch matches Confirmed::Replayed(permit) && permit_present == (permit is Some))
}

}
