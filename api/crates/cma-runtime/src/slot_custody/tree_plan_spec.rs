verus! {

pub open spec fn tree_candidate_rule(pid: i32, member: Option<i32>, candidate: bool) -> bool {
    candidate <==> (pid > 1 && member != Some(pid))
}

pub open spec fn tree_member_rule(pid: i32, started: u64, parent: i32, parent_seen: Option<(i32, Option<u64>)>, member: Option<Member>) -> bool {
    let eligible = parent_seen matches Some((seen, stamp)) && seen == parent
        && (stamp is None || (stamp matches Some(prior) && prior <= started));
    &&& (member is Some) <==> eligible
    &&& member matches Some(row) ==> {
        &&& row.pid == pid
        &&& row.started == started
        &&& row.parent == parent
        &&& parent_seen == Some((parent, row.parent_started))
    }
}

pub open spec fn tree_complete_rule(before: usize, after: usize, done: bool) -> bool {
    done <==> before == after
}

pub open spec fn tree_pinned_start_rule(expected: u64, observed: Option<u64>, same: bool) -> bool {
    same <==> observed == Some(expected)
}

pub open spec fn tree_parent_rule(member: &Member, retained_parent: Option<i32>, action: TreeParent) -> bool {
    &&& (action is Exclude) <==> retained_parent != Some(member.parent)
    &&& (action is Retain) <==> (retained_parent == Some(member.parent) && member.parent_started is None)
    &&& action matches TreeParent::Observe(pid) ==> pid == member.parent
}

pub open spec fn tree_parent_confirmed_rule<E>(parent_started: Option<u64>, observed: Result<Option<u64>, E>, keep: bool) -> bool {
    keep <==> (parent_started is Some && observed == Ok(parent_started))
}

pub open spec fn tree_signal_succeeded_rule<E>(observation: Result<bool, E>, used: bool) -> bool {
    used <==> observation == Ok(true)
}

pub open spec fn tree_signal_count_rule(before: usize, used: bool, total: Option<usize>) -> bool {
    let count = before as int + if used { 1int } else { 0int };
    &&& (total is None) <==> count > usize::MAX as int
    &&& total matches Some(after) ==> after as int == count
}

pub open spec fn tree_grace_signals_rule(graceful: bool, resume: i32, term: i32, plan: Option<[i32; 2]>) -> bool {
    &&& (plan is Some) <==> graceful
    &&& plan matches Some(signals) ==> signals@[0] == resume && signals@[1] == term
}

pub open spec fn tree_grace_step_rule<T>(empty: bool, remaining: Option<Option<T>>, action: TreeClose<T>) -> bool {
    &&& (action == TreeClose::Exited(0)) <==> empty
    &&& !empty ==> {
        &&& remaining is None ==> action is CheckDeadline
        &&& remaining == Some(None) ==> action is Escalate
        &&& remaining matches Some(Some(period)) ==> action == TreeClose::Pause(period)
    }
}

pub open spec fn tree_grace_pause_rule(seconds: u64, nanos: u32, pause: Option<(u64, u32)>) -> bool {
    &&& (pause is None) <==> (seconds, nanos) == (0u64, 0u32)
    &&& pause matches Some(duration) ==> duration == (seconds, nanos)
}

pub open spec fn tree_kill_signal_rule(kill: i32, signals: [i32; 1]) -> bool {
    signals@[0] == kill
}

pub open spec fn tree_kill_step_rule<T>(empty: bool, remaining: Option<Option<(u64, u32)>>, interval: T, action: TreeClose<T>) -> bool {
    &&& (action == TreeClose::Exited(0)) <==> empty
    &&& !empty ==> {
        &&& remaining is None ==> action is CheckDeadline
        &&& (remaining == Some(None) || remaining == Some(Some((0u64, 0u32)))) ==> action == TreeClose::Exited(70)
        &&& (remaining matches Some(Some((seconds, nanos))) && (seconds != 0 || nanos != 0)) ==> action == TreeClose::Pause(interval)
    }
}

pub open spec fn tree_pin_if_current_rule<P>(pin: P, expected: u64, observed: Option<u64>, retained: Option<P>) -> bool {
    &&& (retained is Some) <==> observed == Some(expected)
    &&& retained matches Some(current) ==> current == pin
}

pub open spec fn tree_grace_wake_rule(interrupted: bool, action: TreeGraceWake) -> bool {
    (action is Escalate) <==> interrupted
}

}
