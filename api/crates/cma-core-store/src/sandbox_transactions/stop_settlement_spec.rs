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

pub open spec fn stop_write_guard_result(
    revision: u64, origin_fence: u64, write_fence: u64, result: Result<StopWriteGuard, StopWriteOverflow>,
) -> bool {
    let revision_fits = revision <= i64::MAX as u64;
    let original_writer = origin_fence == write_fence;
    let origin_fits = origin_fence <= i64::MAX as u64;
    match result {
        Err(StopWriteOverflow::Revision) => !revision_fits,
        Err(StopWriteOverflow::OriginFence) => revision_fits && !original_writer && !origin_fits,
        Ok(guard) => {
            &&& revision_fits
            &&& guard.revision as int == revision as int
            &&& if original_writer {
                guard.admitted_fence.is_none()
            } else {
                origin_fits && guard.admitted_fence == Some(origin_fence as i64)
            }
            &&& guard.kind@ == "stop_agent"@
            &&& guard.phase@ == "executing"@
            &&& guard.expiry@ == "$op_lease.lease_until_ms"@
            &&& guard.live_comparison@ == "$gt"@
            &&& guard.clock@ == "$$NOW"@
        },
    }
}

}
