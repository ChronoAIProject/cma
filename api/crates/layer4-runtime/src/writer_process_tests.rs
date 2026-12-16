use super::*;
use std::path::{Path, PathBuf};

struct ProcFixture(PathBuf);

impl ProcFixture {
    fn new(pids: &[i32]) -> Self {
        let root = std::env::temp_dir().join(format!("cma-proc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        for pid in pids {
            std::fs::create_dir(root.join(pid.to_string())).unwrap();
        }
        Self(root)
    }
}

impl Drop for ProcFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pid(path: &Path) -> i32 {
    assert_eq!(path.file_name().unwrap(), "stat");
    path.parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn vanished_processes_do_not_hide_remaining_writers() {
    let fixture = ProcFixture::new(&[41, 42, 43, 44]);
    let table = process_table_from(&fixture.0, |path| match pid(path) {
        41 => Err(std::io::Error::from_raw_os_error(libc::ESRCH)),
        42 => Err(std::io::Error::from_raw_os_error(libc::ENOENT)),
        43 => Ok(stat(43, "writer (with spaces)", 'S', 1, 43, 43, 100)),
        44 => Ok(stat(44, "child", 'R', 43, 44, 44, 101)),
        _ => unreachable!(),
    })
    .expect("a process can exit between /proc enumeration and reading its stat");
    assert_eq!(table.len(), 2);
    assert_eq!((table[&43].group, table[&43].started), (43, 100));
    let writers = writer_states(&table, &BTreeSet::from([43]), None);
    assert_eq!(writers, BTreeMap::from([(43, 'S'), (44, 'R')]));
}

fn stat(
    pid: i32,
    name: &str,
    state: char,
    parent: i32,
    group: i32,
    session: i32,
    start: u64,
) -> String {
    format!(
        "{pid} ({name}) {state} {parent} {group} {session} {} {start}",
        ["0"; 15].join(" ")
    )
}

#[test]
fn session_fallback_requires_all_remaining_processes_to_be_attributed() {
    let record = |pid, parent, session, start| {
        parse_stat(
            pid,
            &stat(pid, "process", 'S', parent, session, session, start),
        )
        .unwrap()
    };
    let supervisor = record(1, 0, 1, 1);
    let sibling = record(5, 1, 5, 100);
    let sibling_child = record(6, 5, 5, 101);
    let mut live = BTreeMap::from([(1, supervisor), (5, sibling), (6, sibling_child)]);
    let siblings = [(5, 100)];
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_ok());

    // Another slot's detached descendant is attributable while its ancestry
    // reaches a verified sibling. A recycled parent cannot establish custody.
    live.insert(7, record(7, 6, 7, 102));
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_ok());
    live.insert(6, record(6, 5, 5, 103));
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_err());
    live.remove(&7);

    // An unconfirmed leader never supplies authority over the process now
    // occupying its PID. Only an independently captured sibling can explain it.
    assert!(verify_fallback_absence(&live, 1, &[], never_relay).is_err());
    assert!(verify_fallback_absence(&live, 1, &[(5, 99)], never_relay).is_err());
    assert!(verify_fallback_absence(&live, 1, &[(5, 100)], never_relay).is_ok());

    // A detached child is still live after its original session leader exits.
    live.insert(8, record(8, 1, 8, 104));
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_err());
    live.remove(&8);
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_ok());

    // A later scan may expose the child only after it loses its original parent.
    live.insert(8, record(8, 1, 8, 104));
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_err());
    live.remove(&8);
    assert!(verify_fallback_absence(&live, 1, &[(5, 99)], never_relay).is_err());
}

fn never_relay(_pid: i32) -> Result<bool, String> {
    Ok(false)
}

#[test]
fn setup_absence_exempts_only_exact_preexisting_identities() {
    // A detached daemon that an installation command left before the setup.
    let mut table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (40, live_record(40, 1, 40, 400)),
    ]);
    let preexisting = BTreeSet::from([(1, 1), (40, 400)]);
    assert_eq!(
        verify_absence_since(&table, 1, &[], &preexisting, never_relay),
        Ok(())
    );
    // The Agent stop path records no identities and still refuses the daemon.
    assert!(verify_fallback_absence(&table, 1, &[], never_relay).is_err());
    assert!(verify_absence_since(&table, 1, &[], &BTreeSet::new(), never_relay).is_err());

    // A process reusing the daemon's PID after it exited is a new writer.
    table.insert(40, live_record(40, 1, 40, 401));
    assert!(verify_absence_since(&table, 1, &[], &preexisting, never_relay).is_err());
    table.insert(40, live_record(40, 1, 40, 400));

    // Processes born after the record are checked, whether detached or
    // children of an exempt process.
    for (pid, parent, session) in [(41, 1, 41), (42, 40, 40)] {
        table.insert(pid, live_record(pid, parent, session, 402));
        assert!(verify_absence_since(&table, 1, &[], &preexisting, never_relay).is_err());
        table.remove(&pid);
    }

    // A later child of a recorded desktop session needs the desktop identity.
    table.insert(50, live_record(50, 1, 50, 300));
    table.insert(51, live_record(51, 50, 50, 403));
    let preexisting = BTreeSet::from([(1, 1), (40, 400), (50, 300)]);
    assert!(verify_absence_since(&table, 1, &[], &preexisting, never_relay).is_err());
    assert_eq!(
        verify_absence_since(&table, 1, &[(50, 300)], &preexisting, never_relay),
        Ok(())
    );
}

#[test]
fn writer_absence_requires_the_current_desktop_identity() {
    let desktop = (5, 100);
    let table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (5, live_record(5, 1, 5, 100)),
        (6, live_record(6, 5, 5, 101)),
        (7, live_record(7, 6, 7, 102)),
    ]);
    assert_eq!(
        verify_writer_absence(&table, 1, Some(desktop), never_relay),
        Ok(())
    );
    assert!(verify_writer_absence(&table, 1, None, never_relay).is_err());
    let changes: [fn(&mut ProcessRecord); 5] = [
        |root: &mut ProcessRecord| root.started += 1,
        |root: &mut ProcessRecord| root.parent = 0,
        |root: &mut ProcessRecord| root.session = 1,
        |root: &mut ProcessRecord| root.group = 1,
        |root: &mut ProcessRecord| root.state = 'Z',
    ];
    for change in changes {
        let mut changed = table.clone();
        change(changed.get_mut(&5).unwrap());
        assert!(verify_writer_absence(&changed, 1, Some(desktop), never_relay).is_err());
    }

    let mut orphaned = table;
    orphaned.get_mut(&7).unwrap().parent = 1;
    assert!(verify_writer_absence(&orphaned, 1, Some(desktop), never_relay).is_err());
}

#[test]
fn writer_absence_with_desktop_still_checks_unattributed_processes() {
    let mut table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (5, live_record(5, 1, 5, 100)),
        (RELAY, live_record(RELAY, 0, RELAY, 110)),
    ]);
    let desktop = Some((5, 100));
    let is_relay = |pid| Ok(pid == RELAY);
    assert_eq!(verify_writer_absence(&table, 1, desktop, is_relay), Ok(()));
    assert_eq!(
        verify_writer_absence(&table, 1, desktop, |_| Err("inspection failed".into())),
        Err("inspection failed".into()),
    );
    table.insert(31, live_record(31, RELAY, RELAY, 111));
    assert!(verify_writer_absence(&table, 1, desktop, is_relay).is_err());
}

fn live_record(pid: i32, parent: i32, session: i32, start: u64) -> ProcessRecord {
    parse_stat(
        pid,
        &stat(pid, "process", 'S', parent, session, session, start),
    )
    .unwrap()
}

const RELAY: i32 = 30;

/// The supervisor, a verified sibling slot and a Kubernetes exec control
/// relay. The relay enters the namespace from outside, so it has no parent
/// here, and it leads its own session.
fn with_exec_relay() -> (BTreeMap<i32, ProcessRecord>, [(i32, u64); 1]) {
    let table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (5, live_record(5, 1, 5, 100)),
        (RELAY, live_record(RELAY, 0, RELAY, 200)),
    ]);
    (table, [(5, 100)])
}

#[test]
fn session_fallback_exempts_a_verified_nonwriting_relay() {
    let (live, siblings) = with_exec_relay();
    let mut inspected = Vec::new();
    let relay = |pid: i32| -> Result<bool, String> {
        inspected.push(pid);
        Ok(pid == RELAY)
    };
    assert_eq!(verify_fallback_absence(&live, 1, &siblings, relay), Ok(()));
    // Attributed processes are never inspected.
    assert_eq!(inspected, [RELAY]);
    // The same process is a writer unless it is proved to be the relay.
    assert!(verify_fallback_absence(&live, 1, &siblings, never_relay).is_err());
}

#[test]
fn session_fallback_refuses_unattributed_writers_beside_the_relay() {
    let (mut live, siblings) = with_exec_relay();
    let relay = |pid: i32| -> Result<bool, String> { Ok(pid == RELAY) };
    // A parentless process and one with a visible parent.
    for (writer, parent) in [(31, 0), (32, 1)] {
        live.insert(writer, live_record(writer, parent, writer, 201));
        assert!(verify_fallback_absence(&live, 1, &siblings, relay).is_err());
        live.remove(&writer);
    }
    assert_eq!(verify_fallback_absence(&live, 1, &siblings, relay), Ok(()));
}

#[test]
fn session_fallback_exempts_a_parented_relay_but_not_a_relay_child() {
    let (mut live, siblings) = with_exec_relay();
    let relays = |pid: i32| -> Result<bool, String> { Ok(matches!(pid, RELAY | 32)) };
    // As in `require_no_other_processes`, a verified relay is exempt even
    // when its parent is visible.
    live.insert(32, live_record(32, 1, 32, 202));
    assert_eq!(verify_fallback_absence(&live, 1, &siblings, relays), Ok(()));
    // A non-relay process spawned by either relay is still a writer.
    for (child, parent) in [(31, RELAY), (33, 32)] {
        live.insert(child, live_record(child, parent, parent, 203));
        assert!(verify_fallback_absence(&live, 1, &siblings, relays).is_err());
        live.remove(&child);
    }
    assert_eq!(verify_fallback_absence(&live, 1, &siblings, relays), Ok(()));
}

#[test]
fn session_fallback_fails_closed_when_relay_inspection_fails() {
    let (mut live, siblings) = with_exec_relay();
    let failed = |_pid: i32| -> Result<bool, String> {
        Err("inspect potential control relay: Permission denied".into())
    };
    assert_eq!(
        verify_fallback_absence(&live, 1, &siblings, failed),
        Err("inspect potential control relay: Permission denied".to_string())
    );
    // An exited relay needs no inspection.
    live.get_mut(&RELAY).unwrap().state = 'Z';
    assert_eq!(verify_fallback_absence(&live, 1, &siblings, failed), Ok(()));
}

#[test]
fn inspection_failures_still_prevent_a_writer_fence() {
    let fixture = ProcFixture::new(&[43]);
    for code in [libc::EACCES, libc::EPERM, libc::EIO] {
        let error =
            process_table_from(&fixture.0, |_| Err(std::io::Error::from_raw_os_error(code)))
                .unwrap_err();
        assert_eq!(
            error,
            format!(
                "inspect process 43: {}",
                std::io::Error::from_raw_os_error(code)
            )
        );
    }
    let error = process_table_from(&fixture.0, |_| Ok("malformed stat".into())).unwrap_err();
    assert_eq!(error, "process 43 has malformed stat");
}

#[test]
fn workspace_recovery_refuses_descendants_siblings_and_stopped_writers() {
    let mut table = BTreeMap::from([
        (
            1,
            ProcessRecord {
                parent: 0,
                group: 1,
                session: 1,
                state: 'S',
                started: 1,
            },
        ),
        (
            10,
            ProcessRecord {
                parent: 1,
                group: 10,
                session: 10,
                state: 'S',
                started: 10,
            },
        ),
    ]);
    assert_eq!(unexpected_live_processes(&table, 10), [1]);
    table.remove(&1);
    for (pid, parent, state) in [(20, 10, 'S'), (21, 1, 'S'), (22, 10, 'T')] {
        table.insert(
            pid,
            ProcessRecord {
                parent,
                group: pid,
                session: pid,
                state,
                started: pid as u64,
            },
        );
    }
    assert_eq!(unexpected_live_processes(&table, 10), [20, 21, 22]);
    for record in table.values_mut() {
        record.state = 'Z';
    }
    assert!(unexpected_live_processes(&table, 10).is_empty());
}

#[test]
fn slot_live_members_includes_detached_descendants_and_excludes_siblings() {
    let table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (10, live_record(10, 1, 10, 10)),
        // Target slot leader + same-session helper + detached PTY shell + nested child +
        // reparented member sharing the detached session.
        (100, live_record(100, 10, 100, 1000)),
        (101, live_record(101, 100, 100, 1001)),
        (102, live_record(102, 101, 102, 1002)),
        (103, live_record(103, 102, 102, 1003)),
        (104, live_record(104, 1, 102, 1004)),
        (105, live_record(105, 104, 105, 1005)),
        // Sibling slot started after target slot, plus its own detached child and a relay.
        (200, live_record(200, 10, 200, 1010)),
        (201, live_record(201, 200, 201, 1011)),
        (RELAY, live_record(RELAY, 0, RELAY, 1020)),
    ]);
    let verified = BTreeSet::from([(100, 1000)]);
    let (leader_present, members) = slot_live_members(&table, 100, 1000, false, &verified).unwrap();
    assert!(leader_present);
    let pids: Vec<i32> = members.iter().map(|(pid, _)| *pid).collect();
    assert_eq!(pids, vec![100, 101, 102, 103, 104, 105]);
}

#[test]
fn slot_live_members_tracks_reparented_verified_detached_child_after_root_exits() {
    // Iteration 2: root 100 exited after SIGTERM; previously verified detached shell 102
    // was reparented to PID 1 and spawned a new child 106 before SIGKILL.
    let table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (10, live_record(10, 1, 10, 10)),
        (102, live_record(102, 1, 102, 1002)),
        (106, live_record(106, 102, 102, 1006)),
        (200, live_record(200, 10, 200, 1010)),
    ]);
    let verified = BTreeSet::from([(100, 1000), (102, 1002)]);
    let (leader_present, members) = slot_live_members(&table, 100, 1000, false, &verified).unwrap();
    assert!(!leader_present);
    let pids: Vec<i32> = members.iter().map(|(pid, _)| *pid).collect();
    assert_eq!(pids, vec![102, 106]);
}

#[test]
fn slot_live_members_ignores_recycled_parent_and_rejects_invalid_identities() {
    // Recycled parent (started=1050 > child started=1002) cannot claim an older process.
    let mut table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (100, live_record(100, 1, 100, 1000)),
        (101, live_record(101, 100, 100, 1050)),
        (102, live_record(102, 101, 102, 1002)),
    ]);
    let verified = BTreeSet::from([(100, 1000)]);
    let (_, members) = slot_live_members(&table, 100, 1000, false, &verified).unwrap();
    let pids: Vec<i32> = members.iter().map(|(pid, _)| *pid).collect();
    assert_eq!(pids, vec![100, 101]);

    // Contradictory process group (pgid == root outside root's session) still fails closed.
    table.insert(
        103,
        parse_stat(103, &stat(103, "escaped", 'S', 1, 100, 103, 1060)).unwrap(),
    );
    assert_eq!(
        slot_live_members(&table, 100, 1000, false, &verified).unwrap_err(),
        "slot process escaped its verified session"
    );

    // Sibling detached session with reparented child remains attributable during fallback scan.
    let fallback_table = BTreeMap::from([
        (1, live_record(1, 0, 1, 1)),
        (5, live_record(5, 1, 5, 100)),
        (7, live_record(7, 5, 7, 102)),
        (9, live_record(9, 1, 7, 104)),
    ]);
    assert_eq!(
        verify_fallback_absence(&fallback_table, 1, &[(5, 100)], never_relay),
        Ok(())
    );
}
