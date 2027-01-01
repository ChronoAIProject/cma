// The exact choices around the pinned effect of a running Restart.

verus! {

pub open spec fn restart_pin_request_rule(lease: &LeaseObservation<'_>, agent: &str, request: &PinRequest<'_>, admitted: bool) -> bool {
    admitted <==> {
        &&& lease.kind is RestartAgent
        &&& lease.phase is Executing
        &&& request.authority == lease.fence
        &&& request.payload_agent@ == agent@
        &&& request.attached_agent@ == agent@
    }
}

pub open spec fn restart_pin_runtime_rule(named: &EffectRuntime<'_>, source: &EffectRuntime<'_>, same: bool) -> bool {
    same <==> {
        &&& named.sandbox@ == source.sandbox@
        &&& named.generation == source.generation
        &&& named.home@ == source.home@
        &&& named.boot@ == source.boot@
    }
}

pub open spec fn restart_pin_end_rule<W, E, P>(completion: Completion<(), W, E, P>, end: PinEnd<W, E>) -> bool {
    match completion {
        Completion::Unchanged(_) => end is Unpinned,
        Completion::Committed(write) => end == PinEnd::<W, E>::Pinned(write),
        Completion::Unknown { write, error, .. } => end == PinEnd::ReadBack { write, error },
    }
}

pub open spec fn restart_running_row_rule(agent: &str, owner: &str, revision: i64, row: &RunningRestartGuard<'_>) -> bool {
    &&& row.agent@ == agent@
    &&& row.owner@ == owner@
    &&& row.revision == revision
    &&& row.status@ == "restarting"@
    &&& row.lease_types@[0]@ == "long"@
    &&& row.lease_types@[1]@ == "int"@
}

pub open spec fn restart_pin_deadline_rule(deadline: i64, headroom: i64, cutoff: Option<i64>) -> bool {
    let bound = deadline as int - headroom as int;
    match cutoff {
        None => headroom < 0 || bound < i64::MIN,
        Some(cutoff) => headroom >= 0 && cutoff as int == bound,
    }
}

}
