verus! {
pub open spec fn stamp_key(stamp: MutationStamp<'_>) -> (u64, Seq<char>, Seq<char>) {
    (stamp.fence, stamp.operation@, stamp.slot@)
}
pub open spec fn restart_receipt_rule(requested: MutationStamp<'_>, observed: MutationStamp<'_>, conversation: &str, returned: &str, accepted: bool) -> bool {
    accepted <==> (stamp_key(requested), conversation@) == (stamp_key(observed), returned@)
}
pub open spec fn stop_receipt_rule(requested: MutationStamp<'_>, observed: MutationStamp<'_>, live: u32, accepted: bool) -> bool {
    accepted <==> (stamp_key(requested) == stamp_key(observed) && live == 0)
}
pub open spec fn scoped_home_routes_missing_rule(configured: bool, scoped: bool, missing: bool) -> bool {
    missing <==> (!configured && scoped)
}
pub open spec fn funded_deadline_rule(funded: Option<u64>, deadline: bool) -> bool {
    deadline <==> funded is Some
}

pub open spec fn idle_bootstrap_proof_key(value: IdleBootstrapView<'_>) -> (u32, u64, Seq<char>, Seq<char>) {
    (value.version, value.pid_start_ticks, value.binary_sha256@, value.process_sha256@)
}
pub open spec fn hosted_idle_bootstrap_readback_rule(observed: Option<IdleBootstrapView<'_>>, expected: Option<IdleBootstrapView<'_>>, matches: bool) -> bool {
    matches <==> match (observed, expected) {
        (None, None) => true,
        (Some(observed), Some(expected)) => idle_bootstrap_proof_key(observed) == idle_bootstrap_proof_key(expected),
        _ => false,
    }
}
pub open spec fn nonexecuting_proof_rule(observed: Option<NonexecutingProofView<'_>>, expected: NonexecutingProofView<'_>, matches: bool) -> bool {
    matches <==> observed is Some && {
        let actual = observed->0;
        &&& actual.version == expected.version
        &&& hosted_idle_bootstrap_readback_rule(actual.idle_bootstrap, expected.idle_bootstrap, true)
        &&& actual.handle@ == expected.handle@
        &&& actual.request_sha256@ == expected.request_sha256@
        &&& actual.home_identity@ == expected.home_identity@
        &&& actual.sandbox_generation == expected.sandbox_generation
        &&& actual.sandbox_resource_version@ == expected.sandbox_resource_version@
        &&& actual.pod_name@ == expected.pod_name@
        &&& actual.pod_uid@ == expected.pod_uid@
        &&& actual.pod_resource_version@ == expected.pod_resource_version@
        &&& actual.runtime_container_id@ == expected.runtime_container_id@
        &&& actual.runtime_restart_count == expected.runtime_restart_count
        &&& actual.state_sha256@ == expected.state_sha256@
    }
}

pub open spec fn retained_suspension_observation_rule(for_retirement: bool, observation: SuspensionObservation) -> bool {
    observation == if for_retirement { SuspensionObservation::Retirement } else { SuspensionObservation::Ordinary }
}
}
