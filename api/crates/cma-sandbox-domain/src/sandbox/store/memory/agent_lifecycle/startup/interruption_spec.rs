verus! {

pub open spec fn startup_interruption_rule(
    interruption: &MemoryStartupInterruption, observed_fence: u64, last_seq: u64,
    lease: Option<LeaseObservation<'_>>, result: bool,
) -> bool {
    let conflicting_occupant = match lease {
        Some(lease) => lease.fence == interruption.fence
            && (lease.id@ != interruption.operation_id@ || lease.kind != interruption.kind),
        None => false,
    };
    result == (observed_fence >= interruption.fence && last_seq >= interruption.cutoff_seq
        && !conflicting_occupant)
}

}
