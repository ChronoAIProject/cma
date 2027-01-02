verus! {

pub open spec fn executes_revive(lease: ObservedLease) -> bool {
    lease.kind is ReviveSandbox && lease.phase is Executing
}

pub open spec fn child_admission_rule(
    revive: ObservedLease, live: Option<ObservedLease>, current_fence: u64, abandoned: Option<ObservedLease>,
    admission: ChildAdmission,
) -> bool {
    let compatible = live matches Some(child) ==> child.kind == revive.kind && child.phase == revive.phase && child.fence == current_fence;
    let own = live matches Some(child) && child.operation@ == revive.operation@;
    let replaceable = live matches Some(child) ==> (abandoned matches Some(old) && old.kind == child.kind && old.operation@ == child.operation@);
    match admission {
        ChildAdmission::Reuse => executes_revive(revive) && compatible && own,
        ChildAdmission::Admit => executes_revive(revive) && compatible && !own && replaceable,
        ChildAdmission::Refuse => !executes_revive(revive) || !compatible || (!own && !replaceable),
    }
}

pub open spec fn revive_admission_time_rule(deadline_ms: i64, limit_ms: u128, admitted: Option<i64>) -> bool {
    let exact = deadline_ms as int - limit_ms as int;
    match admitted {
        Some(admitted) => limit_ms as int <= i64::MAX as int && admitted as int == exact,
        None => limit_ms as int > i64::MAX as int || exact < i64::MIN as int,
    }
}

pub open spec fn first_child_fence_rule(current: u64, next: Option<u64>) -> bool {
    match next {
        Some(next) => next as int == current as int + 1 && next as int <= i64::MAX as int,
        None => current as int + 1 > i64::MAX as int,
    }
}

pub open spec fn stored_operation_fence_rule(stored: Option<i64>, fence: Option<u64>) -> bool {
    match fence {
        Some(fence) => fence > 0 && stored is Some && stored->0 as int == fence as int,
        None => stored matches Some(value) ==> value <= 0,
    }
}

pub open spec fn known_fence_rule(stored: StoredValue<i64>, fence: StoredValue<u64>) -> bool {
    match stored {
        StoredValue::Present(value) if value > 0 => fence matches StoredValue::Present(known) && known as int == value as int,
        StoredValue::Absent => fence is Absent,
        _ => fence is Malformed,
    }
}

pub open spec fn fence_only_envelope_rule(fields: usize, alone: bool) -> bool {
    alone == (fields == 1)
}

pub open spec fn settled_child_lease_rule(
    settled_operation: Option<&str>, settled_fence: Option<u64>, operation: &str, fence: u64, done: bool,
) -> bool {
    done == ((settled_operation matches Some(settled) && settled@ == operation@) && settled_fence == Some(fence))
}

pub open spec fn agent_work_pending_rule(status: AgentStatus, skill_with_origin: bool, pending: bool) -> bool {
    pending == (status is Starting || status is Stopping || status is Restarting || status is Deleting
        || (status is Ready && skill_with_origin))
}

}
