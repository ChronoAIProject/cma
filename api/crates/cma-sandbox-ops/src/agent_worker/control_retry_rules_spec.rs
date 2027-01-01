verus! {

pub open spec fn control_retry_admission_rule(
    custody: &ControlRetryCustody<'_>,
    claim: Option<bool>,
    result: ControlRetryAdmission<'_>,
) -> bool {
    &&& (result is StaleFence) <==> (custody is StaleFence)
    &&& (result is Superseded) <==> (custody is Superseded || (custody is CheckClaim && claim == Some(false)))
    &&& (result is CheckClaim) <==> (custody is CheckClaim && claim.is_none())
    &&& (result is Publish) <==> (custody is CheckClaim && claim == Some(true))
    &&& (result matches ControlRetryAdmission::Publish(lease) ==> *custody == ControlRetryCustody::CheckClaim(lease))
}

}
