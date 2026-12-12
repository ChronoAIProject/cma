//! Decisions of the slot custodian that need no kernel: which processes form
//! its subtree in a process table snapshot, how one observed process is
//! signalled, and how long the close sequence may run.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::{Duration, Instant};

use super::{EXIT_CLOSED, EXIT_NOT_EMPTIED};
use crate::writer_process::ProcessRecord;

/// A process below the custodian, with the parent that made it a member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) pid: i32,
    pub(super) started: u64,
    pub(super) parent: i32,
    /// `None` for a direct child of the custodian.
    pub(super) parent_started: Option<u64>,
}

/// Every process below `root` in one snapshot, each after its parent.
///
/// A direct child keeps its PID until `root` reaps it, so its record is
/// exact. A deeper process joins only through a member that is not younger
/// than itself: a parent PID recycled before the scan read that parent could
/// otherwise adopt an unrelated older process.
pub(super) fn subtree(table: &BTreeMap<i32, ProcessRecord>, root: i32) -> Vec<Member> {
    let mut known = BTreeMap::from([(root, None::<u64>)]);
    let mut members = Vec::new();
    loop {
        let before = members.len();
        for (&pid, record) in table {
            if pid <= 1 || known.contains_key(&pid) {
                continue;
            }
            let Some(&parent_started) = known.get(&record.parent) else {
                continue;
            };
            if parent_started.is_some_and(|started| started > record.started) {
                continue;
            }
            known.insert(pid, Some(record.started));
            members.push(Member {
                pid,
                started: record.started,
                parent: record.parent,
                parent_started,
            });
        }
        if members.len() == before {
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
pub(super) fn signal_pinned<C: ProcessControl>(
    control: &mut C,
    pid: i32,
    started: u64,
    signals: &[i32],
) -> io::Result<bool> {
    let Some(pin) = control.pin(pid)? else {
        return Ok(false);
    };
    if control.started(pid)? != Some(started) {
        return Ok(false);
    }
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
pub(super) fn signal_members<C: ProcessControl>(
    control: &mut C,
    root: i32,
    members: &[Member],
    signals: &[i32],
) -> usize {
    let mut kept = BTreeSet::from([root]);
    let mut signalled = 0;
    for member in members {
        if !kept.contains(&member.parent) {
            continue;
        }
        if let Some(parent_started) = member.parent_started {
            let parent = control.started(member.parent);
            if !matches!(parent, Ok(Some(started)) if started == parent_started) {
                continue;
            }
        }
        kept.insert(member.pid);
        if matches!(
            signal_pinned(control, member.pid, member.started, signals),
            Ok(true)
        ) {
            signalled += 1;
        }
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
pub(super) fn close(tree: &mut impl Tree, graceful: bool, bounds: &Bounds) -> i32 {
    if graceful {
        tree.signal(&[libc::SIGCONT, libc::SIGTERM]);
        let deadline = Instant::now() + bounds.grace;
        loop {
            if tree.reap() {
                return EXIT_CLOSED;
            }
            let now = Instant::now();
            if now >= deadline || tree.pause(deadline - now) {
                break;
            }
        }
    }
    let deadline = Instant::now() + bounds.kill;
    loop {
        tree.signal(&[libc::SIGKILL]);
        if tree.reap() {
            return EXIT_CLOSED;
        }
        if Instant::now() >= deadline {
            return EXIT_NOT_EMPTIED;
        }
        tree.pause(bounds.poll);
    }
}
