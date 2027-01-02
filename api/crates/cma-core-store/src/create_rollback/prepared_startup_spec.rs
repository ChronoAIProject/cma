verus! {

pub open spec fn unpublished_prepared_startup_result<S>(
    expected: &str, lease: &LeaseObservation<'_>, status: AgentStatus,
    stop: Option<&S>, conversation: Option<&str>, generation: Option<u64>, allowed: bool,
) -> bool {
    let original = (lease.id@, lease.fence, lease.origin) == (expected@, 1u64, 1u64)
        && (lease.kind is StartAgent) && (lease.phase is Executing);
    let unopened = original && (status is Starting)
        && stop is None && conversation is None && generation is None;
    &&& (allowed <==> unopened)
}

}
