use cma_operation_runner::agent_ownership::RetirementIntent;
use cma_operation_runner::containment::{retain_retirement_timer, retirement_start, RetirementStart};
use vstd::prelude::*;

use cma_operation_runner::ownership::OwnerIdentity;

verus! {

pub fn check_retain_retirement_timer() {
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "manager", epoch: 9, protocol: 1 };
    let newer = OwnerIdentity { agent_id: "agent", instance_id: "manager", epoch: 10, protocol: 1 };
    let other_protocol = OwnerIdentity { agent_id: "agent", instance_id: "manager", epoch: 9, protocol: 2 };
    let foreign: &[OwnerIdentity<'_>] = &[newer, other_protocol];
    let missing = retain_retirement_timer(owner, foreign);
    assert(!missing); // checks retain_retirement_timer_result with check_retain_retirement_timer in containment::timer_retention_uses_the_entire_owner_identity
    let observed: &[OwnerIdentity<'_>] = &[newer, owner];
    let present = retain_retirement_timer(owner, observed);
    let empty = retain_retirement_timer(owner, &[]);
    assert(present);
    assert(!empty);
}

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
