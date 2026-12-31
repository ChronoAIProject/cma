//! Checked custody decisions for one retained process tree.

use crate::slot_custody_plan::{EXIT_CLOSED, EXIT_NOT_EMPTIED};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tree_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(candidate => ensures tree_candidate_rule(pid, member, candidate)))]
pub fn tree_candidate(pid: i32, member: Option<i32>) -> bool {
    pid > 1 && member != Some(pid)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub pid: i32,
    pub started: u64,
    pub parent: i32,
    pub parent_started: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(member => ensures tree_member_rule(pid, started, parent, parent_seen, member)))]
pub fn tree_member(
    pid: i32,
    started: u64,
    parent: i32,
    parent_seen: Option<(i32, Option<u64>)>,
) -> Option<Member> {
    match parent_seen {
        None => None,
        Some((seen, _)) if seen != parent => None,
        Some((_, Some(prior))) if prior > started => None,
        Some((_, parent_started)) => Some(Member {
            pid,
            started,
            parent,
            parent_started,
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(done => ensures tree_complete_rule(before, after, done)))]
pub fn tree_complete(before: usize, after: usize) -> bool {
    before == after
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures tree_pinned_start_rule(expected, observed, same)))]
pub fn tree_pinned_start(expected: u64, observed: Option<u64>) -> bool {
    observed == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TreeParent {
    Exclude,
    Retain,
    Observe(i32),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures tree_parent_rule(member, retained_parent, action)))]
pub fn tree_parent(member: &Member, retained_parent: Option<i32>) -> TreeParent {
    if retained_parent != Some(member.parent) {
        return TreeParent::Exclude;
    }
    match member.parent_started {
        Some(_) => TreeParent::Observe(member.parent),
        None => TreeParent::Retain,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures tree_parent_confirmed_rule(parent_started, observed, keep)))]
pub fn tree_parent_confirmed<E>(
    parent_started: Option<u64>,
    observed: Result<Option<u64>, E>,
) -> bool {
    match observed {
        Ok(current) => parent_started.is_some() && current == parent_started,
        Err(_) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(used => ensures tree_signal_succeeded_rule(observation, used)))]
pub fn tree_signal_succeeded<E>(observation: Result<bool, E>) -> bool {
    matches!(observation, Ok(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures tree_signal_count_rule(before, used, total)))]
pub fn tree_signal_count(before: usize, used: bool) -> Option<usize> {
    if used {
        before.checked_add(1)
    } else {
        Some(before)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures tree_grace_signals_rule(graceful, resume, term, plan)))]
pub fn tree_grace_signals(graceful: bool, resume: i32, term: i32) -> Option<[i32; 2]> {
    if graceful {
        Some([resume, term])
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TreeClose<T> {
    Exited(i32),
    CheckDeadline,
    Pause(T),
    Escalate,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures tree_grace_step_rule(empty, remaining, action)))]
pub fn tree_grace_step<T>(empty: bool, remaining: Option<Option<T>>) -> TreeClose<T> {
    if empty {
        return TreeClose::Exited(EXIT_CLOSED);
    }
    match remaining {
        None => TreeClose::CheckDeadline,
        Some(None) => TreeClose::Escalate,
        Some(Some(duration)) => TreeClose::Pause(duration),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(pause => ensures tree_grace_pause_rule(seconds, nanos, pause)))]
pub fn tree_grace_pause(seconds: u64, nanos: u32) -> Option<(u64, u32)> {
    if seconds == 0 && nanos == 0 {
        None
    } else {
        Some((seconds, nanos))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(signals => ensures tree_kill_signal_rule(kill, signals)))]
pub fn tree_kill_signal(kill: i32) -> [i32; 1] {
    [kill]
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures tree_kill_step_rule(empty, remaining, interval, action)))]
pub fn tree_kill_step<T>(
    empty: bool,
    remaining: Option<Option<(u64, u32)>>,
    interval: T,
) -> TreeClose<T> {
    if empty {
        return TreeClose::Exited(EXIT_CLOSED);
    }
    match remaining {
        None => TreeClose::CheckDeadline,
        Some(None | Some((0, 0))) => TreeClose::Exited(EXIT_NOT_EMPTIED),
        Some(Some(_)) => TreeClose::Pause(interval),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures tree_pin_if_current_rule(pin, expected, observed, retained)))]
pub fn tree_pin_if_current<P>(pin: P, expected: u64, observed: Option<u64>) -> Option<P> {
    if tree_pinned_start(expected, observed) {
        Some(pin)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures tree_grace_wake_rule(interrupted, action)))]
pub fn tree_grace_wake(interrupted: bool) -> TreeGraceWake {
    if interrupted {
        TreeGraceWake::Escalate
    } else {
        TreeGraceWake::Continue
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TreeGraceWake {
    Escalate,
    Continue,
}
