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

pub open spec fn stop_runtime_evidence_result(generation: u64, boot: &str, home: &str, result: bool) -> bool {
    let has_runtime = generation != 0 && boot@.len() > 0;
    result == (has_runtime && home@.len() > 0)
}

}
