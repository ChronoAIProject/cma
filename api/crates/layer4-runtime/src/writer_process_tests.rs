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

#[cfg(target_os = "linux")]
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
    assert!(verify_fallback_absence(&live, 1, &siblings).is_ok());

    // Another slot's detached descendant is attributable while its ancestry
    // reaches a verified sibling. A recycled parent cannot establish custody.
    live.insert(7, record(7, 6, 7, 102));
    assert!(verify_fallback_absence(&live, 1, &siblings).is_ok());
    live.insert(6, record(6, 5, 5, 103));
    assert!(verify_fallback_absence(&live, 1, &siblings).is_err());
    live.remove(&7);

    // An unconfirmed leader never supplies authority over the process now
    // occupying its PID. Only an independently captured sibling can explain it.
    assert!(verify_fallback_absence(&live, 1, &[]).is_err());
    assert!(verify_fallback_absence(&live, 1, &[(5, 99)]).is_err());
    assert!(verify_fallback_absence(&live, 1, &[(5, 100)]).is_ok());

    // A detached child is still live after its original session leader exits.
    live.insert(8, record(8, 1, 8, 104));
    assert!(verify_fallback_absence(&live, 1, &siblings).is_err());
    live.remove(&8);
    assert!(verify_fallback_absence(&live, 1, &siblings).is_ok());

    // A later scan may expose the child only after it loses its original parent.
    live.insert(8, record(8, 1, 8, 104));
    assert!(verify_fallback_absence(&live, 1, &siblings).is_err());
    live.remove(&8);
    assert!(verify_fallback_absence(&live, 1, &[(5, 99)]).is_err());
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
