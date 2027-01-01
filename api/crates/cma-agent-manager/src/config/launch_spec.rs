verus! {

pub open spec fn launch_allowance_rule(allow_visitor: bool, result: LaunchAllowance) -> bool {
    match result {
        LaunchAllowance::Baseline => !allow_visitor,
        LaunchAllowance::Visitor => allow_visitor,
    }
}

}
