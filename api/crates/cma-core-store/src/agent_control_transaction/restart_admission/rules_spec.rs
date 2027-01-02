verus! {

pub open spec fn restart_caller_rule(asks: &AskedRestart<'_>, authorized: bool, valid_key: bool, allowed: bool) -> bool {
    allowed <==> {
        &&& asks.caller@ == asks.owner@ && authorized
        &&& asks.claimed_by@ == asks.caller@
        &&& asks.operation@ == asks.expected@
        &&& valid_key
    }
}

pub open spec fn restart_repeated_rule(stored: &RepeatedRestart<'_>, agent: &str, revision: u64, answers: bool) -> bool {
    answers <==> {
        &&& stored.agent@ == agent@
        &&& 0 < stored.revision <= revision
        &&& stored.timed && stored.incarnation > 1
        &&& stored.stop@ != ""@
    }
}

pub open spec fn restart_stop_rule(stop: &NamedStop<'_>, fence: u64, expected: &NamedStop<'_>, same: bool) -> bool {
    same <==> {
        &&& stop.agent@ == expected.agent@
        &&& stop.workspace@ == expected.workspace@ && stop.sandbox@ == expected.sandbox@
        &&& stop.operation@ == expected.operation@
        &&& fence > 0
    }
}

#[verifier::prophetic]
pub open spec fn restart_schedule_rule<'a, L, F: FnOnce(&'a L) -> bool>(
    accepted: u64, current: u64, active: bool, lease: Option<&'a L>, qualified: F, kept: bool,
) -> bool {
    if accepted != current {
        kept
    } else if kept {
        active && (lease matches Some(lease) && qualified.ensures((lease,), true))
    } else {
        active ==> (lease matches Some(lease) ==> qualified.ensures((lease,), false))
    }
}

pub open spec fn restart_later_rule<S>(source: Option<S>, later: bool, named: Option<S>) -> bool {
    named == if later { source } else { None }
}

pub open spec fn restart_record_rule(later: bool, repaired: bool, record: RuntimeRecord) -> bool {
    match record {
        RuntimeRecord::Unneeded => !later,
        RuntimeRecord::Stored => later && repaired,
        RuntimeRecord::Expected => later && !repaired,
    }
}

pub open spec fn restart_proof_rule<T>(previous: MajorOpKind, acknowledged: T, rolled_back: T, proof: Option<T>) -> bool {
    proof == if previous is StopAgent { Some(acknowledged) } else if previous is RestartAgent { Some(rolled_back) } else { None }
}

pub open spec fn restart_order_rule(stored: Option<u64>, recorded: Option<u64>, kept: bool) -> bool {
    kept <==> (recorded matches Some(recorded) ==> (stored matches Some(stored) && stored >= recorded))
}

pub open spec fn restart_limit_rule(live: u64, limit: u8, full: Option<u8>) -> bool {
    match full {
        None => live < limit,
        Some(named) => live >= limit && named == if live > 255 { 255 } else { live as int },
    }
}

pub open spec fn restart_wake_rule<T>(status: AgentStatus, sandbox: T, woken: Option<T>) -> bool {
    woken == if status is Restarting { Some(sandbox) } else { None }
}

pub open spec fn restart_capacity_rule(entries: usize, capacity: AppendCapacity) -> bool {
    capacity == if entries == 0 { AppendCapacity::Normal } else { AppendCapacity::StopOrFailure }
}

}
