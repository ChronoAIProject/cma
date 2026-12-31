verus! {

pub open spec fn retain_retirement_timer_result(
    owner: OwnerIdentity<'_>, observed: &[OwnerIdentity<'_>], retain: bool,
) -> bool {
    retain <==> exists |i: int| 0 <= i < observed@.len()
        && crate::ownership::owner_identity_result(#[trigger] observed@[i], owner, true)
}

pub open spec fn retirement_start_result(
    eligible: bool, intent: RetirementIntent, result: RetirementStart,
) -> bool {
    &&& (result is Keep <==> !eligible)
    &&& (result is ReleaseDisplacedThenCooperate <==> eligible && intent is Cooperative)
}

}
