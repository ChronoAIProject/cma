verus! {

pub open spec fn control_proof_rule(same_request: bool, permitted: Option<bool>, proved: ControlAuthority) -> bool {
    match proved {
        ControlAuthority::Unread => same_request && permitted is None,
        ControlAuthority::Proved => same_request && permitted == Some(true),
        ControlAuthority::Refused => !same_request || permitted == Some(false),
    }
}

} // verus!
