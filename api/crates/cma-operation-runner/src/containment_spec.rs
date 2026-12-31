verus! {

pub open spec fn retirement_start_result(
    eligible: bool, intent: RetirementIntent, result: RetirementStart,
) -> bool {
    &&& (result is Keep <==> !eligible)
    &&& (result is ReleaseDisplacedThenCooperate <==> eligible && intent is Cooperative)
}

}
