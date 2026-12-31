verus! {

pub open spec fn unqualified_receiver_rule(detached: bool, verdict: ReceiverVerdict) -> bool {
    &&& !(verdict is Qualified)
    &&& (verdict is Contradicted) == detached
}

pub open spec fn receiver_marker_rule(
    detached: bool, marker_matches: bool, verdict: ReceiverVerdict,
) -> bool {
    &&& (verdict is Qualified) == marker_matches
    &&& (verdict is Contradicted) == (detached && !marker_matches)
}

pub open spec fn same_name_rule(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(one), Some(other)) => one@ == other@,
        _ => left is None && right is None,
    }
}

pub open spec fn receiver_pool_rule(
    pool: Option<ReceiverPool<'_>>, origin: ReceiverClaim<'_>, generation: u64, matches: bool,
) -> bool {
    matches == (pool matches Some(held) && held.claim matches Some(claim) && {
        &&& !(held.cleaned || held.cleanup_recorded)
        &&& held.request_matches
        &&& generation == claim.runtime_generation
        &&& origin.uid@ == claim.uid@ && origin.name@ == claim.name@
        &&& same_name_rule(origin.sandbox_name, claim.sandbox_name)
    })
}

pub open spec fn receiver_is_bound(binding: ReceiverBinding<'_>, generation: u64) -> bool {
    &&& binding.provision_generation == Some(generation)
    &&& binding.boot_is_valid && binding.home_is_valid
}

pub open spec fn cold_receiver_rule(
    detached: bool, binding: Option<ReceiverBinding<'_>>, generation: u64, verdict: ReceiverVerdict,
) -> bool {
    &&& (verdict is Qualified) == (binding matches Some(bound) && bound.origin matches Some(origin) && {
        &&& receiver_is_bound(bound, generation)
        &&& detached ==> origin.runtime_generation == generation
        &&& !detached ==> receiver_pool_rule(bound.pool, origin, generation, true)
    })
    &&& (verdict is Contradicted) == (detached && binding is Some && !(verdict is Qualified))
}

pub open spec fn home_dispatch_rule(read: HomeDispatchRead, sent: Result<bool, ()>) -> bool {
    &&& (sent is Ok) == (read is Missing || read == HomeDispatchRead::Marker { has_home: true, matches: true })
    &&& sent matches Ok(flag) ==> flag == !(read is Missing)
}

} // verus!
