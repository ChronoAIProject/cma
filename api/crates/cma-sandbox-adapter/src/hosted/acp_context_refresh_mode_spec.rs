verus! {

pub open spec fn admitted_goal_absence_rule(observed: bool, allowed: bool) -> bool {
    allowed <==> observed
}

}
