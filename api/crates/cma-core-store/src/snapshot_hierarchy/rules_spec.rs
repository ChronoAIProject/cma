verus! {

pub open spec fn snapshot_session_rule(enabled: bool, target: HierarchyTarget, used: bool) -> bool {
    used <==> enabled && !(target is Workspace)
}

pub open spec fn repeated_attempt_rule(failure: AttemptFailure, repeated: bool) -> bool {
    repeated <==> failure == (AttemptFailure::Driver { transient: true })
}

pub open spec fn batch_read_rule(requested: usize, maximum: usize, read: BatchRead) -> bool {
    &&& (read is Empty <==> requested == 0)
    &&& (read is Invalid <==> requested > 0 && requested > maximum)
}

pub open spec fn missing_start_rule(active_turn: Option<u64>, known: Option<&str>, missing: bool) -> bool {
    missing <==> known is None && active_turn is Some
}

}
