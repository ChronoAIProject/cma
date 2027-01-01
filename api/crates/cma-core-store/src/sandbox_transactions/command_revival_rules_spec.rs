verus! {

pub open spec fn revival_member_rule(status: SandboxStatus, routed: bool, needed: bool) -> bool {
    needed <==> (status is Paused && routed)
}

pub open spec fn revival_proof_rule<T, E>(observed: Option<Result<T, E>>, holds: bool) -> bool {
    holds <==> (observed is Some ==> observed->0 is Ok)
}

pub open spec fn revival_receipt_rule(matched: u64, modified: u64, left: bool) -> bool {
    left <==> (matched == 1 && modified == 1)
}

pub open spec fn revival_confirmed_rule(found: Option<bool>, confirmed: bool) -> bool {
    confirmed <==> found != Some(false)
}

} // verus!
