//! Decisions of the slot custodian that need no kernel: which processes form
//! its subtree in a process table snapshot, how one observed process is
//! signalled, and how long the close sequence may run.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::{Duration, Instant};

use crate::writer_process::ProcessRecord;
pub(super) use cma_runtime::slot_tree_plan::Member;
use cma_runtime::slot_tree_plan::{
    tree_candidate, tree_complete, tree_grace_pause, tree_grace_signals, tree_grace_step,
    tree_grace_wake, tree_kill_signal, tree_kill_step, tree_member, tree_parent,
    tree_parent_confirmed, tree_pin_if_current, tree_signal_count, tree_signal_succeeded,
    TreeClose, TreeGraceWake, TreeParent,
};

/// Every process below `root` in one snapshot, each after its parent.
///
/// A direct child keeps its PID until `root` reaps it, so its record is
/// exact. A deeper process joins only through a member that is not younger
/// than itself: a parent PID recycled before the scan read that parent could
/// otherwise adopt an unrelated older process.
// formal: core — Retain only reachable descendants with the checked parent identity. | slot_tree_plan::tree_member
pub(super) fn subtree(table: &BTreeMap<i32, ProcessRecord>, root: i32) -> Vec<Member> {
    let mut known = BTreeMap::from([(root, None::<u64>)]);
    let mut members = Vec::new();
    loop {
        let before = members.len();
        for (&pid, record) in table {
            // The snapshot's retained key is the observed process membership.
            if !tree_candidate(pid, known.get_key_value(&pid).map(|(key, _)| *key)) {
                continue;
            }
            let parent = known
                .get_key_value(&record.parent)
                .map(|(key, stamp)| (*key, *stamp));
            if let Some(member) = tree_member(pid, record.started, record.parent, parent) {
                known.insert(member.pid, Some(member.started));
                members.push(member);
            }
        }
        if tree_complete(before, members.len()) {
            return members;
        }
    }
}

/// The kernel operations needed to signal one observed process.
pub(super) trait ProcessControl {
    type Pin;
    /// Pin the process that holds `pid` now; `None` when no process does.
    fn pin(&mut self, pid: i32) -> io::Result<Option<Self::Pin>>;
    /// Start time of the process that holds `pid` now; `None` when none does.
    fn started(&mut self, pid: i32) -> io::Result<Option<u64>>;
    /// Signal the pinned process; `false` when it has already exited.
    fn send(&mut self, pin: &Self::Pin, signal: i32) -> io::Result<bool>;
}

/// Send `signals` in order to `pid` only while it is the process that
/// started at `started`. The pin fixes the receiver before the start time is
/// read again, so a PID recycled after the snapshot is never signalled.
// formal: core — Check the pinned PID's observed start time before any signal. | slot_tree_plan::tree_pin_if_current
pub(super) fn signal_pinned<C: ProcessControl>(
    control: &mut C,
    pid: i32,
    started: u64,
    signals: &[i32],
) -> io::Result<bool> {
    let Some(pin) = control.pin(pid)? else {
        return Ok(false);
    };
    let observed = control.started(pid)?;
    let Some(pin) = tree_pin_if_current(pin, started, observed) else {
        return Ok(false);
    };
    for &signal in signals {
        if !control.send(&pin, signal)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Signal each member whose membership still holds after the snapshot. A
/// deeper member is kept only while its parent still has the observed start
/// time: that parent then held its PID from before the member's record was
/// read. Returns the number of processes signalled.
// formal: core — Check each retained parent and count only successful delivery to its matching process. | slot_tree_plan::tree_parent
pub(super) fn signal_members<C: ProcessControl>(
    control: &mut C,
    root: i32,
    members: &[Member],
    signals: &[i32],
) -> usize {
    let mut kept = BTreeSet::from([root]);
    let mut signalled = 0;
    for member in members {
        match tree_parent(member, kept.get(&member.parent).copied()) {
            TreeParent::Exclude => continue,
            TreeParent::Retain => {}
            TreeParent::Observe(parent) => {
                let observed = control.started(parent);
                if !tree_parent_confirmed(member.parent_started, observed) {
                    continue;
                }
            }
        }
        kept.insert(member.pid);
        let delivered = signal_pinned(control, member.pid, member.started, signals);
        // Each successful result comes from a distinct position in this slice.
        signalled = tree_signal_count(signalled, tree_signal_succeeded(delivered))
            .expect("a success count fits the observed members slice");
    }
    signalled
}

/// The custodian's remaining processes, as the close sequence sees them.
pub(super) trait Tree {
    /// Signal every process below the custodian, each signal in order.
    fn signal(&mut self, signals: &[i32]);
    /// Reap every exited child; `true` once no child remains.
    fn reap(&mut self) -> bool;
    /// Wait up to `limit` for a child to exit or a close request to arrive.
    /// Returns `true` when the grace period must end now.
    fn pause(&mut self, limit: Duration) -> bool;
}

pub(super) struct Bounds {
    pub(super) grace: Duration,
    pub(super) kill: Duration,
    pub(super) poll: Duration,
}

/// Close the tree and return the custodian's exit status. A graceful close
/// continues and terminates every member, then waits up to the grace period.
/// Kill rounds then repeat, because a member can fork between a snapshot and
/// its signal, until no child remains or the bound passes.
// formal: core — Send the checked grace and kill phases until reaping or the exact deadline. | slot_tree_plan::tree_kill_step
pub(super) fn close(tree: &mut impl Tree, graceful: bool, bounds: &Bounds) -> i32 {
    // signal(7) defines the native resume, terminate and kill effects.
    if let Some(signals) = tree_grace_signals(graceful, libc::SIGCONT, libc::SIGTERM) {
        tree.signal(&signals);
        let deadline = Instant::now() + bounds.grace;
        loop {
            let empty = tree.reap();
            if let TreeClose::Exited(status) = tree_grace_step::<Duration>(empty, None) {
                return status;
            }
            let now = Instant::now();
            let remaining = deadline.checked_duration_since(now).and_then(|period| {
                tree_grace_pause(period.as_secs(), period.subsec_nanos())
                    .map(|(seconds, nanos)| Duration::new(seconds, nanos))
            });
            match tree_grace_step(false, Some(remaining)) {
                TreeClose::Pause(period) => {
                    if matches!(tree_grace_wake(tree.pause(period)), TreeGraceWake::Escalate) {
                        break;
                    }
                }
                TreeClose::Escalate => break,
                _ => unreachable!("the grace deadline was just observed"),
            }
        }
    }
    let deadline = Instant::now() + bounds.kill;
    loop {
        tree.signal(&tree_kill_signal(libc::SIGKILL));
        let empty = tree.reap();
        if let TreeClose::Exited(status) = tree_kill_step(empty, None, bounds.poll) {
            return status;
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .map(|period| (period.as_secs(), period.subsec_nanos()));
        match tree_kill_step(false, Some(remaining), bounds.poll) {
            TreeClose::Exited(status) => return status,
            TreeClose::Pause(period) => {
                tree.pause(period);
            }
            _ => unreachable!("the kill deadline was just observed"),
        }
    }
}
