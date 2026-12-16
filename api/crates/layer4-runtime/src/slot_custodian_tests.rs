use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::tree::{self, Bounds, Member, ProcessControl, Tree};
use super::*;
use crate::writer_process::ProcessRecord;

/// Agent bridge tests start this test binary as the slot custodian.
#[test]
#[ignore = "started by agent bridge tests as the slot custodian"]
fn slot_custodian_fixture() {
    if std::env::var_os(PROGRAM_ENV).is_none() {
        return;
    }
    // SAFETY: the bridge moved the slot's output pipe to descriptor 3 so the
    // test harness could not write into it. Restore it before the program
    // inherits standard output.
    unsafe {
        libc::dup2(3, 1);
        libc::close(3);
    }
    std::process::exit(run_command());
}

/// Mutation: in `closed`, accept every exit code as closed, or no signal.
#[test]
fn closed_accepts_only_statuses_that_prove_no_descendant() {
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::ExitStatus;

    use crate::writer_process::slot_process_group::SlotCloseError;

    let exit = |code: i32| ExitStatus::from_raw(code << 8);
    let killed = ExitStatus::from_raw;
    assert!(closed(exit(EXIT_CLOSED)).is_ok());
    assert!(matches!(
        closed(exit(EXIT_NOT_EMPTIED)),
        Err(SlotCloseError::NotEmptied)
    ));
    // Either close request ends a custodian whose handlers are not yet
    // installed, which has started no program.
    assert!(closed(killed(libc::SIGTERM)).is_ok());
    assert!(closed(killed(libc::SIGUSR1)).is_ok());
    assert!(matches!(
        closed(killed(libc::SIGKILL)),
        Err(SlotCloseError::CustodyLost(_))
    ));
    assert!(matches!(
        closed(exit(1)),
        Err(SlotCloseError::CustodyLost(_))
    ));
    // A custodian that never started the program has no descendant.
    let enoent = exit(EXIT_NOT_STARTED + libc::ENOENT);
    assert!(closed(enoent).is_ok());
    assert_eq!(not_started(enoent), Some(libc::ENOENT));
    assert_eq!(not_started(exit(EXIT_NOT_STARTED)), Some(0));
    for started in [
        exit(EXIT_CLOSED),
        exit(EXIT_NOT_EMPTIED),
        killed(libc::SIGKILL),
    ] {
        assert_eq!(not_started(started), None);
    }
}

#[test]
fn not_started_status_keeps_an_errno_that_fits() {
    let status = |error| not_started_status(&error);
    assert_eq!(
        status(std::io::Error::from_raw_os_error(libc::EACCES)),
        EXIT_NOT_STARTED + libc::EACCES
    );
    assert_eq!(
        status(std::io::Error::from_raw_os_error(256 - EXIT_NOT_STARTED)),
        EXIT_NOT_STARTED
    );
    assert_eq!(status(std::io::Error::other("no errno")), EXIT_NOT_STARTED);
}

fn record(parent: i32, started: u64) -> ProcessRecord {
    ProcessRecord {
        parent,
        group: parent,
        session: parent,
        state: 'S',
        started,
    }
}

fn pids(members: &[Member]) -> Vec<i32> {
    members.iter().map(|member| member.pid).collect()
}

#[test]
fn subtree_follows_parent_links_from_the_custodian_only() {
    // 10 is the custodian and 11 its program. 12 detached and was adopted by
    // 10; 13 is its child. 20 and 21 are a sibling slot, 30 a desktop and 31
    // a Sandbox daemon adopted by the supervisor.
    let table = BTreeMap::from([
        (1, record(0, 1)),
        (10, record(1, 100)),
        (11, record(10, 101)),
        (12, record(10, 150)),
        (13, record(12, 151)),
        (20, record(1, 102)),
        (21, record(20, 103)),
        (30, record(1, 50)),
        (31, record(1, 60)),
    ]);
    let members = tree::subtree(&table, 10);
    assert_eq!(pids(&members), [11, 12, 13]);
    assert_eq!(
        members[2],
        Member {
            pid: 13,
            started: 151,
            parent: 12,
            parent_started: Some(150),
        }
    );
    assert_eq!(members[0].parent_started, None);
}

#[test]
fn subtree_refuses_an_older_process_under_a_recycled_parent_pid() {
    // 13 was read while PID 14 still belonged to an unrelated older process.
    // The program's child then received PID 14 before the scan reached it.
    let table = BTreeMap::from([
        (10, record(1, 100)),
        (11, record(10, 101)),
        (13, record(14, 200)),
        (14, record(11, 300)),
    ]);
    assert_eq!(pids(&tree::subtree(&table, 10)), [11, 14]);
}

/// PIDs mapped to the start time of the process that holds each one now.
#[derive(Default)]
struct FakeKernel {
    current: BTreeMap<i32, u64>,
    sent: Vec<(i32, u64, i32)>,
}

impl ProcessControl for FakeKernel {
    type Pin = (i32, u64);

    fn pin(&mut self, pid: i32) -> io::Result<Option<(i32, u64)>> {
        Ok(self.current.get(&pid).map(|&started| (pid, started)))
    }

    fn started(&mut self, pid: i32) -> io::Result<Option<u64>> {
        Ok(self.current.get(&pid).copied())
    }

    fn send(&mut self, pin: &(i32, u64), signal: i32) -> io::Result<bool> {
        if self.current.get(&pin.0) != Some(&pin.1) {
            return Ok(false);
        }
        self.sent.push((pin.0, pin.1, signal));
        Ok(true)
    }
}

#[test]
fn pinned_signal_never_reaches_a_recycled_pid() {
    let mut kernel = FakeKernel {
        current: BTreeMap::from([(21, 900), (22, 300)]),
        ..FakeKernel::default()
    };
    // 21 was observed at start 200. Its PID now belongs to another process.
    assert!(!tree::signal_pinned(&mut kernel, 21, 200, &[libc::SIGKILL]).unwrap());
    assert!(!tree::signal_pinned(&mut kernel, 23, 400, &[libc::SIGKILL]).unwrap());
    let signals = [libc::SIGCONT, libc::SIGTERM];
    assert!(tree::signal_pinned(&mut kernel, 22, 300, &signals).unwrap());
    assert_eq!(
        kernel.sent,
        [(22, 300, libc::SIGCONT), (22, 300, libc::SIGTERM)]
    );
}

#[test]
fn deeper_members_need_their_parent_after_the_snapshot() {
    let member = |pid, started, parent, parent_started| Member {
        pid,
        started,
        parent,
        parent_started,
    };
    let members = [
        member(11, 101, 10, None),
        member(12, 150, 11, Some(101)),
        member(13, 160, 12, Some(150)),
        member(14, 170, 11, Some(101)),
    ];
    // 12 exited after the snapshot and its PID was recycled, so its recorded
    // child 13 can no longer be proved to descend from the custodian.
    let mut kernel = FakeKernel {
        current: BTreeMap::from([(11, 101), (12, 999), (13, 160), (14, 170)]),
        ..FakeKernel::default()
    };
    assert_eq!(
        tree::signal_members(&mut kernel, 10, &members, &[libc::SIGKILL]),
        2
    );
    let signalled = kernel.sent.iter().map(|sent| sent.0).collect::<Vec<_>>();
    assert_eq!(signalled, [11, 14]);
}

/// Each SIGKILL round stops one generation, which has just forked the next.
#[derive(Default)]
struct ForkChain {
    generations: usize,
    killable: bool,
    terminable: bool,
    immediate: bool,
    signals: Vec<i32>,
}

impl Tree for ForkChain {
    fn signal(&mut self, signals: &[i32]) {
        for &signal in signals {
            self.signals.push(signal);
            if (signal == libc::SIGKILL && self.killable)
                || (signal == libc::SIGTERM && self.terminable)
            {
                self.generations = self.generations.saturating_sub(1);
            }
        }
    }

    fn reap(&mut self) -> bool {
        self.generations == 0
    }

    fn pause(&mut self, limit: Duration) -> bool {
        std::thread::sleep(limit.min(Duration::from_millis(1)));
        self.immediate
    }
}

fn bounds(grace: Duration, kill: Duration) -> Bounds {
    Bounds {
        grace,
        kill,
        poll: Duration::from_millis(1),
    }
}

#[test]
fn close_repeats_kill_rounds_until_no_child_remains() {
    let mut chain = ForkChain {
        generations: 5,
        killable: true,
        ..ForkChain::default()
    };
    let bounds = bounds(Duration::ZERO, Duration::from_secs(1));
    assert_eq!(tree::close(&mut chain, false, &bounds), EXIT_CLOSED);
    assert_eq!(chain.signals, [libc::SIGKILL; 5]);
}

#[test]
fn close_reports_a_tree_it_cannot_empty_within_its_bound() {
    let mut chain = ForkChain {
        generations: 1,
        ..ForkChain::default()
    };
    let started = Instant::now();
    let bounds = bounds(Duration::from_millis(20), Duration::from_millis(50));
    assert_eq!(tree::close(&mut chain, true, &bounds), EXIT_NOT_EMPTIED);
    assert!(started.elapsed() < Duration::from_secs(1));
    let (graceful, killed) = chain.signals.split_at(2);
    assert_eq!(graceful, [libc::SIGCONT, libc::SIGTERM]);
    assert!(killed.iter().all(|&signal| signal == libc::SIGKILL));
}

#[test]
fn graceful_close_continues_terminates_and_ends_when_the_tree_is_gone() {
    let mut chain = ForkChain {
        generations: 1,
        terminable: true,
        ..ForkChain::default()
    };
    let started = Instant::now();
    let bounds = bounds(Duration::from_secs(10), Duration::from_secs(1));
    assert_eq!(tree::close(&mut chain, true, &bounds), EXIT_CLOSED);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(chain.signals, [libc::SIGCONT, libc::SIGTERM]);
}

#[test]
fn immediate_request_ends_the_grace_period() {
    let mut chain = ForkChain {
        generations: 2,
        killable: true,
        immediate: true,
        ..ForkChain::default()
    };
    let started = Instant::now();
    let bounds = bounds(Duration::from_secs(10), Duration::from_secs(1));
    assert_eq!(tree::close(&mut chain, true, &bounds), EXIT_CLOSED);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(
        chain.signals,
        [libc::SIGCONT, libc::SIGTERM, libc::SIGKILL, libc::SIGKILL]
    );
}

/// A shell line that leaves `sleep` in a session of its own after its parent
/// has exited, so only a subreaper can still reach it. The process records
/// its PID in `$HOME/<record>` first.
pub(crate) fn orphan(record: &str, ignore_term: bool) -> String {
    let trap = if ignore_term { "trap \"\" TERM; " } else { "" };
    format!(
        "( setsid /bin/sh -c '{trap}echo \"$$\" > \"$HOME/{record}\"; exec sleep 600' \
         </dev/null >/dev/null 2>&1 & )\n"
    )
}

/// The live process holding `pid`, if any; an exited one is not live.
pub(crate) fn observe(pid: i32) -> Option<ProcessRecord> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let record = crate::writer_process::parse_stat(pid, &stat).ok()?;
    (!matches!(record.state, 'Z' | 'X')).then_some(record)
}

pub(crate) fn start_time(pid: i32) -> Option<u64> {
    observe(pid).map(|record| record.started)
}

/// Whether the process observed as `(pid, started)` still runs. A process
/// that reuses the PID has another start time.
pub(crate) fn alive((pid, started): (i32, u64)) -> bool {
    start_time(pid) == Some(started)
}

/// Wait up to two seconds for a process signalled elsewhere to end.
pub(crate) async fn ended(identity: (i32, u64)) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    while alive(identity) {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
}

/// The process that recorded its PID in `path`, once it has.
pub(crate) async fn identity(path: &std::path::Path) -> (i32, u64) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let observed = std::fs::read_to_string(path)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok())
                .and_then(|pid| start_time(pid).map(|started| (pid, started)));
            if let Some(identity) = observed {
                return identity;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the test process recorded its PID")
}

/// SIGKILL the process observed as `(pid, started)`, never a later holder of
/// its PID. `false` when it had already exited.
pub(crate) fn kill_exact((pid, started): (i32, u64)) -> bool {
    let Some(pin) = open_pidfd(pid).unwrap() else {
        return false;
    };
    start_time(pid) == Some(started) && send_signal(&pin, libc::SIGKILL).unwrap()
}

#[path = "slot_custodian_bridge_tests.rs"]
mod bridge;
