use cma_operation_runner::agent_ownership::RetirementIntent;
use cma_operation_runner::containment::{retirement_start, RetirementStart};
use vstd::prelude::*;

verus! {

pub fn check_retirement_start(eligible: bool, intent: RetirementIntent) {
    let plan = retirement_start(eligible, intent);
    assert(plan is Inactive ==> eligible);
    assert(intent is Inactive ==> plan is Keep || plan is Inactive);
    assert(plan is Keep <==> !eligible);
    let cooperative = retirement_start(true, RetirementIntent::Cooperative);
    assert(cooperative is ReleaseDisplacedThenCooperate); // checks retirement_start_result with check_retirement_start in containment::retirement_releases_displacement_only_for_cooperative_admission
    let inactive = retirement_start(true, RetirementIntent::Inactive);
    let pending = retirement_start(false, RetirementIntent::Cooperative);
    assert(inactive is Inactive && pending is Keep);
}

}
