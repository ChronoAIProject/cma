verus! {

pub open spec fn orphan_handle_matches_rule(expected: &[u8], observed: &[u8], same: bool) -> bool {
    same <==> expected@ =~= observed@
}

pub open spec fn retain_orphan_runtime_rule(
    authority: &OrphanRuntimeAuthority<'_>,
    observed_handle: &[u8],
    observed_generation: u64,
    retain: bool,
) -> bool {
    let settled = authority.current is None
        && (authority.status is Paused || authority.status is Retiring || authority.status is Retired)
        && !authority.has_provision && !authority.has_live_operation && !authority.has_checkpoint;
    let current = match authority.current {
        Some(binding) => binding.handle@ =~= observed_handle@ || binding.generation is None,
        None => false,
    };
    let suspended = match authority.suspended_handle {
        Some(handle) => handle@ =~= observed_handle@,
        None => false,
    };
    let home = authority.home_released == Some(false)
        && crate::rules::prefix_matches(observed_handle@, b"agent-sandbox:"@);
    retain <==> (current || suspended || home || observed_generation > authority.high_water
        || (observed_generation == authority.high_water && !settled))
}

}
