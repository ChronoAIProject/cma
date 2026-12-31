verus! {

pub open spec fn forward_publication_result(
    before: SandboxStatus, after: SandboxStatus, plan: Option<ForwardPublication>,
) -> bool {
    ((plan matches Some(step) && step is Pause) <==> (before is Pausing && after is Paused))
        && ((plan matches Some(step) && step is Revive) <==> (before is Reviving && after is Active))
}

}
