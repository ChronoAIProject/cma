#[cfg(any(target_os = "linux", test))]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
const TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(target_os = "linux")]
const POLL: Duration = Duration::from_millis(10);

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy)]
pub(super) struct ProcessRecord {
    pub parent: i32,
    pub group: i32,
    pub session: i32,
    pub state: char,
    pub started: u64,
}

#[cfg(target_os = "linux")]
#[path = "slot_process_group.rs"]
pub(crate) mod slot_process_group;

#[cfg(all(test, target_os = "linux"))]
pub(super) fn quiesce(
    roots: &BTreeSet<i32>,
    supervisor: Option<i32>,
) -> Result<(Vec<i32>, u32), String> {
    let deadline = Instant::now() + TIMEOUT;
    let mut stopped = BTreeSet::new();
    let mut observed_quiet = false;
    loop {
        let table = process_table().inspect_err(|_| resume_best_effort_set(&stopped))?;
        let states = writer_states(&table, roots, supervisor);
        let running = states
            .iter()
            .filter_map(|(pid, state)| (!quiet(*state)).then_some(*pid))
            .collect::<Vec<_>>();
        if running.is_empty() {
            if observed_quiet {
                let count = states
                    .values()
                    .filter(|state| !matches!(state, 'Z' | 'X'))
                    .count();
                return u32::try_from(count)
                    .map(|count| (stopped.into_iter().collect(), count))
                    .map_err(|_| "writer count exceeds its wire bound".into());
            }
            observed_quiet = true;
        } else {
            observed_quiet = false;
            for pid in running {
                match signal(pid, libc::SIGSTOP, "stop") {
                    Ok(true) => {
                        stopped.insert(pid);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        resume_best_effort_set(&stopped);
                        return Err(error);
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            resume_best_effort_set(&stopped);
            return Err("writers did not positively quiesce before the deadline".into());
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
fn writer_states(
    table: &BTreeMap<i32, ProcessRecord>,
    roots: &BTreeSet<i32>,
    supervisor: Option<i32>,
) -> BTreeMap<i32, char> {
    let mut selected = table
        .iter()
        .filter_map(|(pid, record)| {
            (roots.contains(pid) || roots.contains(&record.session)).then_some(*pid)
        })
        .collect::<BTreeSet<_>>();
    if let Some(root) = supervisor {
        selected.insert(root);
    }
    loop {
        let before = selected.len();
        for (pid, record) in table {
            if selected.contains(&record.parent) {
                selected.insert(*pid);
            }
        }
        if selected.len() == before {
            break;
        }
    }
    if let Some(root) = supervisor {
        selected.remove(&root);
    }
    selected
        .into_iter()
        .filter_map(|pid| table.get(&pid).map(|record| (pid, record.state)))
        .collect()
}

/// Unlike checkpoint quiescence, recovery does not stop or trust an unknown
/// writer, including an older supervisor ancestor.
#[cfg(any(target_os = "linux", test))]
fn unexpected_live_processes(table: &BTreeMap<i32, ProcessRecord>, supervisor: i32) -> Vec<i32> {
    table
        .iter()
        .filter_map(|(pid, record)| {
            (*pid != supervisor && !matches!(record.state, 'Z' | 'X')).then_some(*pid)
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) async fn verify_slot_namespace_absence(
    siblings: &[(i32, u64)],
    preexisting: &BTreeSet<(i32, u64)>,
) -> Result<(), String> {
    let supervisor = std::process::id() as i32;
    let relay = crate::writer_control_relay::is_nonwriting_relay;
    let started = Instant::now();
    let mut quiet = false;
    loop {
        match verify_absence_since(&process_table()?, supervisor, siblings, preexisting, relay) {
            Ok(()) if quiet => return Ok(()),
            Ok(()) => quiet = true,
            Err(error) if started.elapsed() >= TIMEOUT => return Err(error),
            Err(_) => quiet = false,
        }
        tokio::time::sleep(POLL).await;
    }
}

/// A process is exempt through `preexisting` only when both its PID and its
/// kernel start time match, so a process that reuses a PID is still checked.
/// `is_relay` decides whether a live process is the fixed non-writing control
/// relay. Production passes `writer_control_relay::is_nonwriting_relay`.
#[cfg(any(target_os = "linux", test))]
pub(super) fn verify_absence_since(
    table: &BTreeMap<i32, ProcessRecord>,
    supervisor: i32,
    siblings: &[(i32, u64)],
    preexisting: &BTreeSet<(i32, u64)>,
    mut is_relay: impl FnMut(i32) -> Result<bool, String>,
) -> Result<(), String> {
    let mut ancestors = BTreeSet::new();
    let mut next = supervisor;
    while next > 0 && ancestors.insert(next) {
        let current = table
            .get(&next)
            .ok_or("supervisor ancestry changed during slot scan")?;
        next = current.parent;
    }
    let verified = siblings
        .iter()
        .copied()
        .filter(|&(pid, started)| live_session_leader(table, pid, started).is_some())
        .collect::<BTreeMap<_, _>>();
    let sibling_processes = session_processes(table, &verified);
    for (pid, record) in table {
        if matches!(record.state, 'Z' | 'X')
            || ancestors.contains(pid)
            || sibling_processes.contains(pid)
            || preexisting.contains(&(*pid, record.started))
        {
            continue;
        }
        // Relay children and processes whose custody cannot be established
        // still prevent the proof.
        if !is_relay(*pid)? {
            #[cfg(all(test, target_os = "linux"))]
            {
                let mut chain = Vec::new();
                let mut current = *pid;
                let own_exe = std::fs::read_link("/proc/self/exe").ok();
                while let Some(parent) = table.get(&current) {
                    if chain.len() >= 16 {
                        break;
                    }
                    let peer = std::fs::read_link(format!("/proc/{current}/exe"))
                        .is_ok_and(|exe| Some(exe) == own_exe);
                    chain.push((current, peer));
                    current = parent.parent;
                }
                return Err(format!("unattributed writer {pid}, supervisor {supervisor}, ancestry (pid, runtime test executable) {chain:?}"));
            }
            #[cfg(not(all(test, target_os = "linux")))]
            return Err("unattributed live processes prevent process-zero proof by session".into());
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn live_session_leader(
    table: &BTreeMap<i32, ProcessRecord>,
    pid: i32,
    started: u64,
) -> Option<&ProcessRecord> {
    table.get(&pid).filter(|root| {
        root.started == started
            && root.session == pid
            && root.group == pid
            && !matches!(root.state, 'Z' | 'X')
    })
}

#[cfg(any(target_os = "linux", test))]
fn session_processes(
    table: &BTreeMap<i32, ProcessRecord>,
    leaders: &BTreeMap<i32, u64>,
) -> BTreeSet<i32> {
    let mut processes = table
        .iter()
        .filter_map(|(&pid, record)| {
            leaders
                .get(&record.session)
                .is_some_and(|started| record.started >= *started)
                .then_some(pid)
        })
        .collect::<BTreeSet<_>>();
    loop {
        let before = processes.len();
        let detached_sessions = processes
            .iter()
            .filter_map(|&pid| {
                let record = table.get(&pid)?;
                (pid > 1 && record.session == pid).then_some((pid, record.started))
            })
            .collect::<BTreeMap<_, _>>();
        for (&pid, record) in table {
            if pid <= 1 {
                continue;
            }
            let by_parent = processes.contains(&record.parent)
                && table
                    .get(&record.parent)
                    .is_some_and(|parent| parent.started <= record.started);
            let by_session = detached_sessions
                .get(&record.session)
                .is_some_and(|&started| record.started >= started);
            if by_parent || by_session {
                processes.insert(pid);
            }
        }
        if processes.len() == before {
            break;
        }
    }
    processes
}

#[cfg(target_os = "linux")]
pub(super) fn require_no_other_processes(
    supervisor: i32,
    desktop: Option<(i32, u64)>,
) -> Result<(), String> {
    verify_writer_absence(
        &process_table()?,
        supervisor,
        desktop,
        crate::writer_control_relay::is_nonwriting_relay,
    )
}

#[cfg(any(target_os = "linux", test))]
fn verify_writer_absence(
    table: &BTreeMap<i32, ProcessRecord>,
    supervisor: i32,
    desktop: Option<(i32, u64)>,
    mut is_relay: impl FnMut(i32) -> Result<bool, String>,
) -> Result<(), String> {
    let desktop_processes = desktop
        .filter(|&(pid, started)| {
            live_session_leader(table, pid, started).is_some_and(|root| root.parent == supervisor)
        })
        .map(|leader| session_processes(table, &BTreeMap::from([leader])))
        .unwrap_or_default();
    let mut remaining = 0;
    for pid in unexpected_live_processes(table, supervisor) {
        if !desktop_processes.contains(&pid) && !is_relay(pid)? {
            remaining += 1;
        }
    }
    if remaining == 0 {
        Ok(())
    } else {
        Err(format!(
            "{remaining} live processes remain alongside the supervisor"
        ))
    }
}

#[cfg(target_os = "linux")]
pub(super) fn process_table() -> Result<BTreeMap<i32, ProcessRecord>, String> {
    process_table_from(std::path::Path::new("/proc"), |path| {
        std::fs::read_to_string(path)
    })
}

#[cfg(any(target_os = "linux", test))]
fn process_table_from(
    proc_root: &std::path::Path,
    mut read_stat: impl FnMut(&std::path::Path) -> std::io::Result<String>,
) -> Result<BTreeMap<i32, ProcessRecord>, String> {
    let mut table = BTreeMap::new();
    for entry in std::fs::read_dir(proc_root).map_err(|error| format!("inspect /proc: {error}"))? {
        let entry = entry.map_err(|error| format!("inspect /proc entry: {error}"))?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let stat = match read_stat(&entry.path().join("stat")) {
            Ok(stat) => stat,
            // A task can exit after enumeration. procfs reports either ENOENT
            // or ESRCH; neither leaves a writer to stop. Other failures must
            // still refuse the checkpoint instead of hiding an unknown writer.
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ESRCH) =>
            {
                continue;
            }
            Err(error) => return Err(format!("inspect process {pid}: {error}")),
        };
        table.insert(pid, parse_stat(pid, &stat)?);
    }
    Ok(table)
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_stat(pid: i32, stat: &str) -> Result<ProcessRecord, String> {
    let (prefix, fields) = stat
        .rsplit_once(')')
        .ok_or_else(|| format!("process {pid} has malformed stat"))?;
    let observed_pid = prefix
        .split_once(" (")
        .and_then(|(pid, _)| pid.parse().ok());
    if observed_pid != Some(pid) {
        return Err(format!("process {pid} has contradictory stat identity"));
    }
    let mut fields = fields.split_whitespace();
    let state = fields
        .next()
        .filter(|field| field.len() == 1)
        .and_then(|field| field.chars().next())
        .ok_or_else(|| format!("process {pid} has no state"))?;
    let parent = number(&mut fields, pid, "parent")?;
    let group = number(&mut fields, pid, "group")?;
    let session = number(&mut fields, pid, "session")?;
    let started = number(&mut fields.skip(15), pid, "start time")?;
    Ok(ProcessRecord {
        parent,
        group,
        session,
        state,
        started,
    })
}

#[cfg(any(target_os = "linux", test))]
fn number<'a, T: std::str::FromStr>(
    fields: &mut impl Iterator<Item = &'a str>,
    pid: i32,
    name: &str,
) -> Result<T, String> {
    fields
        .next()
        .and_then(|field| field.parse().ok())
        .ok_or_else(|| format!("process {pid} has no {name}"))
}

#[cfg(all(test, target_os = "linux"))]
fn quiet(state: char) -> bool {
    matches!(state, 'T' | 't' | 'Z' | 'X')
}

#[cfg(all(test, target_os = "linux"))]
fn signal(pid: i32, signal: i32, operation: &str) -> Result<bool, String> {
    if unsafe { libc::kill(pid, signal) } == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(false);
    }
    Err(format!("{operation} writer process {pid}: {error}"))
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn resume(members: &[i32]) -> Result<(), String> {
    for pid in members {
        signal(*pid, libc::SIGCONT, "resume")?;
    }
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let table = process_table()?;
        if members.iter().all(|pid| {
            table
                .get(pid)
                .is_none_or(|record| !matches!(record.state, 'T' | 't'))
        }) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("writers did not positively resume before the deadline".into());
        }
        for pid in members {
            signal(*pid, libc::SIGCONT, "resume")?;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(all(test, not(target_os = "linux")))]
pub(super) fn resume(_members: &[i32]) -> Result<(), String> {
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn resume_best_effort(members: &[i32]) {
    for pid in members {
        let _ = signal(*pid, libc::SIGCONT, "resume");
    }
}

#[cfg(all(test, not(target_os = "linux")))]
pub(super) fn resume_best_effort(_members: &[i32]) {}

#[cfg(all(test, target_os = "linux"))]
fn resume_best_effort_set(members: &BTreeSet<i32>) {
    resume_best_effort(&members.iter().copied().collect::<Vec<_>>());
}

#[cfg(test)]
#[path = "writer_process_tests.rs"]
mod tests;
