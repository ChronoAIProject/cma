use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::{parse_stat, process_table, verify_fallback_absence, ProcessRecord};

const GRACE: Duration = Duration::from_millis(500);
const DEADLINE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(10);

/// Create before spawn and enter in the child before exec. A known
/// nondelegated root permits session containment. Any error after creation
/// must keep the slot from starting without its expected cgroup.
pub(crate) struct SlotCgroup {
    path: PathBuf,
    processes: File,
    kill: File,
    events: File,
    membership: String,
}

impl SlotCgroup {
    pub(crate) fn create(boot: &str, slot: &str, operation: &str) -> io::Result<Option<Self>> {
        let membership = fs::read_to_string("/proc/self/cgroup")?;
        let Some(member) = membership.lines().find_map(|line| line.strip_prefix("0::")) else {
            return Ok(None);
        };
        let relative = std::path::Path::new(member)
            .strip_prefix("/")
            .map_err(io::Error::other)?;
        if !relative
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            return Err(io::Error::other("invalid cgroup membership path"));
        }
        let mount = std::path::Path::new("/sys/fs/cgroup");
        let member_root = mount.join(relative);
        let root = if member_root.join("cgroup.controllers").try_exists()? {
            member_root
        } else {
            // A private mount can expose the delegated root at its top level.
            if !mount.join("cgroup.controllers").try_exists()? {
                return Ok(None);
            }
            let members = fs::read_to_string(mount.join("cgroup.procs"))?;
            let own_pid = std::process::id().to_string();
            if !members.lines().any(|pid| pid == own_pid) {
                return Err(io::Error::other("cannot verify delegated cgroup root"));
            }
            mount.to_owned()
        };
        let mut digest = Sha256::new();
        for part in [boot, slot, operation] {
            digest.update((part.len() as u64).to_be_bytes());
            digest.update(part.as_bytes());
        }
        let name = format!("cma-agent-{:x}", digest.finalize());
        let path = root.join(&name);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::EROFS | libc::EACCES | libc::EPERM)
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        let child = (|| {
            let open_write = |name| {
                OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(path.join(name))
            };
            Ok(Self {
                processes: open_write("cgroup.procs")?,
                kill: open_write("cgroup.kill")?,
                events: OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(path.join("cgroup.events"))?,
                path: path.clone(),
                membership: format!("{}/{name}", member.trim_end_matches('/')),
            })
        })();
        if child.is_err() {
            if let Err(error) = fs::remove_dir(&path) {
                tracing::warn!(%error, "could not remove unused slot cgroup");
            }
        }
        child.map(Some)
    }

    pub(crate) fn entry_file(&self) -> &File {
        &self.processes
    }

    fn populated(&self) -> io::Result<bool> {
        use std::os::unix::fs::FileExt as _;
        let mut bytes = [0_u8; 256];
        let len = self.events.read_at(&mut bytes, 0)?;
        let events = std::str::from_utf8(&bytes[..len]).map_err(io::Error::other)?;
        match events
            .lines()
            .find_map(|line| line.strip_prefix("populated "))
        {
            Some("0") => Ok(false),
            Some("1") => Ok(true),
            _ => Err(io::Error::other("invalid cgroup populated state")),
        }
    }

    pub(crate) async fn kill_and_wait_empty(&self) -> Result<(), String> {
        self.kill().map_err(|error| error.to_string())?;
        tokio::time::timeout(DEADLINE, async {
            while self.populated().map_err(|error| error.to_string())? {
                tokio::time::sleep(POLL).await;
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|_| "unconfirmed slot cgroup still has live processes".to_owned())?
    }

    pub(crate) fn kill(&self) -> io::Result<()> {
        write_control(self.kill.as_raw_fd(), b"1")
    }
}

impl Drop for SlotCgroup {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir(&self.path) {
            tracing::warn!(%error, "could not remove slot cgroup");
        }
    }
}

fn write_control(fd: i32, command: &[u8; 1]) -> io::Result<()> {
    // SAFETY: the fd stays open and the command supplies one initialized byte.
    if unsafe { libc::write(fd, command.as_ptr().cast(), command.len()) } == 1 {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

/// Held with the bridge from spawn through verified finality. A failed
/// quiescence attempt leaves custody available for a retry.
pub(crate) struct SlotProcessGroup {
    root: i32,
    start: u64,
    cgroup: Option<Arc<SlotCgroup>>,
}

/// Capture the session while its original child handle is still held.
pub(crate) fn capture_slot_leader(pid: i32) -> Option<(i32, u64)> {
    if pid <= 1 {
        return None;
    }
    let record = read_process(pid).ok()??;
    (record.session == pid
        && record.group == pid
        && record.parent == std::process::id() as i32
        && is_live(record))
    .then_some((pid, record.started))
}

impl SlotProcessGroup {
    pub(crate) fn capture(
        identity: (i32, u64),
        cgroup: Option<Arc<SlotCgroup>>,
    ) -> Result<Self, String> {
        let (root, start) = identity;
        if capture_slot_leader(root) != Some(identity) {
            return Err("slot leader no longer has its spawn-time identity".into());
        }
        if let Some(group) = &cgroup {
            if !group.populated().map_err(|error| error.to_string())? {
                return Err("slot cgroup is empty after spawn".into());
            }
            let membership = fs::read_to_string(format!("/proc/{root}/cgroup"))
                .map_err(|error| format!("inspect slot leader membership: {error}"))?;
            if !membership.lines().any(|line| {
                line.strip_prefix("0::")
                    .is_some_and(|member| member == group.membership)
            }) {
                return Err("slot leader is outside its delegated cgroup".into());
            }
        }
        Ok(Self {
            root,
            start,
            cgroup,
        })
    }

    pub(crate) fn identity(&self) -> (i32, u64) {
        (self.root, self.start)
    }

    pub(crate) async fn quiesce(&self, siblings: &[(i32, u64)]) -> Result<(), String> {
        let started = Instant::now();
        let result = self.quiesce_inner(started, siblings).await;
        let containment = if self.cgroup.is_some() {
            "cgroup"
        } else {
            "session"
        };
        match &result {
            Ok(()) => tracing::info!(
                event = "slot_quiescence",
                root_pid = self.root,
                containment,
                live_processes = 0,
                elapsed_ms = started.elapsed().as_millis() as u64,
            ),
            Err(error) => tracing::warn!(
                event = "slot_quiescence",
                root_pid = self.root,
                containment,
                outcome = "unconfirmed",
                %error,
            ),
        }
        result
    }

    async fn quiesce_inner(&self, started: Instant, siblings: &[(i32, u64)]) -> Result<(), String> {
        if let Some(group) = &self.cgroup {
            group
                .kill()
                .map_err(|error| format!("kill slot cgroup: {error}"))?;
        }
        let mut quiet = false;
        let mut verified = BTreeSet::from([(self.root, self.start)]);
        loop {
            let (leader_present, members) = self.live_members()?;
            if !leader_present
                && !members.is_empty()
                && !members
                    .iter()
                    .any(|(pid, record)| verified.contains(&(*pid, record.started)))
            {
                return Err("slot session has no member with a verified identity".into());
            }
            verified.extend(members.iter().map(|(pid, record)| (*pid, record.started)));
            let cgroup_populated = self
                .cgroup
                .as_deref()
                .map(SlotCgroup::populated)
                .transpose()
                .map_err(|error| format!("inspect slot cgroup: {error}"))?
                .unwrap_or(false);
            if members.is_empty() && !cgroup_populated {
                if self.cgroup.is_none() {
                    verify_fallback_absence(
                        &process_table()?,
                        std::process::id() as i32,
                        siblings,
                        crate::writer_control_relay::is_nonwriting_relay,
                    )?;
                }
                if quiet {
                    return Ok(());
                }
                quiet = true;
            } else {
                quiet = false;
                let signal = if started.elapsed() < GRACE {
                    libc::SIGTERM
                } else {
                    libc::SIGKILL
                };
                // Recheck through pidfds to avoid signalling a recycled
                // numeric PID or process-group ID between observation and kill.
                for (pid, record) in members {
                    signal_member(pid, record, signal)?;
                }
            }
            if started.elapsed() >= DEADLINE {
                return Err("slot processes did not exit before the deadline".into());
            }
            tokio::time::sleep(POLL).await;
        }
    }

    fn live_members(&self) -> Result<(bool, Vec<(i32, ProcessRecord)>), String> {
        let table = process_table()?;
        if table.get(&self.root).is_some_and(|record| {
            record.started != self.start || record.group != self.root || record.session != self.root
        }) {
            return Err("slot leader identity changed".into());
        }
        let mut members = Vec::new();
        for (&pid, &record) in &table {
            if !is_live(record) {
                continue;
            }
            if record.session == self.root {
                if record.started < self.start {
                    return Err("slot session contains a contradictory process identity".into());
                }
                members.push((pid, record));
            } else if record.group == self.root
                || (self.cgroup.is_none()
                    && table
                        .get(&record.parent)
                        .is_some_and(|parent| parent.session == self.root))
            {
                return Err("slot process escaped its verified session".into());
            }
        }
        Ok((table.contains_key(&self.root), members))
    }
}

fn is_live(record: ProcessRecord) -> bool {
    !matches!(record.state, 'Z' | 'X')
}

fn read_process(pid: i32) -> Result<Option<ProcessRecord>, String> {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => parse_stat(pid, &stat).map(Some),
        Err(error) if process_exited(&error) => Ok(None),
        Err(error) => Err(format!("inspect slot process {pid}: {error}")),
    }
}

fn process_exited(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH))
}

fn signal_member(pid: i32, expected: ProcessRecord, signal: i32) -> Result<(), String> {
    // SAFETY: pidfd_open takes an integer PID and flags and returns a new fd.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if fd < 0 {
        let error = io::Error::last_os_error();
        return if process_exited(&error) {
            Ok(())
        } else {
            Err(format!("pin slot process {pid}: {error}"))
        };
    }
    // SAFETY: pidfd_open returned a new fd owned by this call.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let Some(record) = read_process(pid)? else {
        return Ok(());
    };
    if record.started != expected.started || record.session != expected.session {
        return Err(format!("slot process {pid} changed identity"));
    }
    // SAFETY: the open fd identifies the observed process. No siginfo payload
    // is needed for these signals.
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if process_exited(&error) {
        return Ok(());
    }
    Err(format!("signal slot process {pid}: {error}"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::CommandExt as _;
    use std::process::Stdio;

    use super::*;

    struct RunningSlot {
        child: tokio::process::Child,
        group: SlotProcessGroup,
        home: PathBuf,
    }

    impl RunningSlot {
        async fn new(cgroup: Option<SlotCgroup>, detached: bool) -> Self {
            let home = std::env::temp_dir().join(format!("cma-slot-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&home).unwrap();
            let membership = cgroup
                .as_ref()
                .map(|group| group.entry_file().try_clone().unwrap());
            let writer = r#"printf '%s\n' "$$" > writer.pid; while :; do printf x >> marker; sleep 0.03; done"#;
            let mut command = tokio::process::Command::new("/bin/sh");
            command
                .args([
                    "-c",
                    if detached {
                        "setsid /bin/sh -c \"$1\" & wait"
                    } else {
                        "nohup /bin/sh -c \"$1\" & wait"
                    },
                    "slot",
                    writer,
                ])
                .current_dir(&home)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            // SAFETY: the child uses setsid and at most one write before exec.
            unsafe {
                command.as_std_mut().pre_exec(move || {
                    if libc::setsid() == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    if let Some(fd) = &membership {
                        write_control(fd.as_raw_fd(), b"0")?;
                    }
                    Ok(())
                });
            }
            let child = command.spawn().unwrap();
            let root = i32::try_from(child.id().unwrap()).unwrap();
            let identity = capture_slot_leader(root).unwrap();
            let group = SlotProcessGroup::capture(identity, cgroup.map(Arc::new)).unwrap();
            Self { child, group, home }
        }

        async fn verify_finality(mut self, detached: bool) {
            let marker = self.home.join("marker");
            let writer = self.home.join("writer.pid");
            tokio::time::timeout(Duration::from_secs(2), async {
                while !marker.try_exists().unwrap() {
                    tokio::time::sleep(POLL).await;
                }
            })
            .await
            .expect("writer produced observable data");
            let writer: i32 = fs::read_to_string(writer).unwrap().trim().parse().unwrap();
            let record = read_process(writer).unwrap().unwrap();
            assert_eq!(record.session != self.group.root, detached);
            self.group.quiesce(&[]).await.unwrap();
            self.child.wait().await.unwrap();
            let count = self.group.live_members().unwrap().1.len();
            assert_eq!(count, 0);
            assert!(read_process(writer)
                .unwrap()
                .is_none_or(|record| !is_live(record)));
            let stopped = fs::read(&marker).unwrap();
            tokio::time::sleep(Duration::from_millis(120)).await;
            assert_eq!(fs::read(marker).unwrap(), stopped);
            eprintln!(
                "slot_root={} writer_pid={writer} live_processes={count} retained_marker_bytes={}",
                self.group.root,
                stopped.len(),
            );
        }
    }

    impl Drop for RunningSlot {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.home) {
                eprintln!("remove test slot home: {error}");
            }
        }
    }

    #[tokio::test]
    async fn v4_slot_stop_clears_nohup_child_and_keeps_home() {
        RunningSlot::new(None, false)
            .await
            .verify_finality(false)
            .await;
    }

    #[tokio::test]
    #[ignore = "requires a writable delegated Linux cgroup v2"]
    async fn v4_slot_linux_cgroup_kills_detached_session() {
        let cgroup = SlotCgroup::create(&std::process::id().to_string(), "detached", "slot-open")
            .unwrap()
            .expect("the qualification fixture must provide a delegated cgroup");
        RunningSlot::new(Some(cgroup), true)
            .await
            .verify_finality(true)
            .await;
    }
}
