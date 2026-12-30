verus! {

pub open spec fn stop_effect_matches_result(authority: StopAuthority, observed: StopEffect, result: bool) -> bool {
    let hierarchy = observed.sandbox@ == authority.sandbox@
        && (observed.workspace matches Some(workspace) && workspace@ == authority.workspace@);
    let custody = observed.origin_fence == authority.origin_fence
        && 1 <= observed.origin_fence <= authority.write_fence
        && observed.authority_fence == authority.write_fence;
    let stopped = observed.effect@ == authority.effect@
        && observed.slot@ == authority.agent@ && observed.live_processes == 0;
    result == (hierarchy && custody && stopped)
}

}
