//! The custodian process itself: child subreaper, the Agent program, one
//! synchronous reaping loop and the bounded close.
//!
//! No signal is ever set to ignored. The handlers only record the request and
//! wake the loop through a nonblocking pipe, so a signal delivered to any
//! thread between a reap and the following poll is never lost.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, IntoRawFd as _, OwnedFd};
use std::os::unix::process::CommandExt as _;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use super::not_started_status;
use super::tree::{self, Bounds, ProcessControl, Tree};

/// `CUSTODIAN_CLOSE` in the supervisor allows for the grace and kill bounds.
const BOUNDS: Bounds = Bounds {
    grace: Duration::from_millis(500),
    kill: Duration::from_secs(10),
    poll: Duration::from_millis(10),
};
/// Children that exit without SIGCHLD are still reaped at this interval.
const IDLE: Duration = Duration::from_secs(1);

static WAKE: AtomicI32 = AtomicI32::new(-1);
static TERMINATE: AtomicBool = AtomicBool::new(false);
static IMMEDIATE: AtomicBool = AtomicBool::new(false);

pub(super) fn run(program: &OsStr, args: &[OsString], scrub: &[String]) -> i32 {
    let wake = match become_subreaper().and_then(|()| install_handlers()) {
        Ok(wake) => wake,
        Err(error) => {
            eprintln!("agent slot custodian could not take custody: {error}");
            return not_started_status(&error);
        }
    };
    let program = match start(program, args, scrub) {
        Ok(pid) => pid,
        Err(error) => {
            eprintln!("agent slot custodian could not start the program: {error}");
            return not_started_status(&error);
        }
    };
    // Only the program and its descendants hold the slot's pipes from here,
    // so the supervisor sees end of output and refused input once they exit.
    if let Err(error) = detach_stdio() {
        eprintln!("agent slot custodian could not release the slot pipes: {error}");
        TERMINATE.store(true, Ordering::SeqCst);
    }
    let mut live = LiveTree {
        custodian: i32::try_from(std::process::id()).unwrap_or(i32::MAX),
        wake,
    };
    loop {
        match reap_children(program) {
            Ok(reaped) if !reaped.watched && !reaped.empty => {}
            // The program has exited, or reaping can no longer be trusted.
            _ => break,
        }
        if TERMINATE.load(Ordering::SeqCst) {
            break;
        }
        live.pause(IDLE);
    }
    tree::close(&mut live, !IMMEDIATE.load(Ordering::SeqCst), &BOUNDS)
}

/// Orphans anywhere below this process are reparented to it, so no child
/// left means no descendant left.
fn become_subreaper() -> io::Result<()> {
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut enabled: libc::c_int = 0;
    if unsafe { libc::prctl(libc::PR_GET_CHILD_SUBREAPER, &mut enabled) } != 0 || enabled != 1 {
        return Err(io::Error::other("child subreaper was not retained"));
    }
    Ok(())
}

extern "C" fn on_signal(signal: libc::c_int) {
    // SAFETY: errno is thread-local and restored before returning.
    let errno = unsafe { *libc::__errno_location() };
    if signal == libc::SIGUSR1 {
        IMMEDIATE.store(true, Ordering::SeqCst);
    }
    if signal != libc::SIGCHLD {
        TERMINATE.store(true, Ordering::SeqCst);
    }
    let fd = WAKE.load(Ordering::SeqCst);
    if fd >= 0 {
        let byte = 1_u8;
        // SAFETY: write is async-signal-safe. A full pipe already wakes the loop.
        unsafe { libc::write(fd, std::ptr::addr_of!(byte).cast(), 1) };
    }
    // SAFETY: as above.
    unsafe { *libc::__errno_location() = errno };
}

/// Returns the read end of the wake pipe.
fn install_handlers() -> io::Result<OwnedFd> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 writes two new descriptors into the array.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe2 returned two descriptors owned by this process.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // The handler writes through this descriptor until the process exits.
    WAKE.store(write.into_raw_fd(), Ordering::SeqCst);
    let handler = on_signal as extern "C" fn(libc::c_int) as *const () as libc::sighandler_t;
    for (signal, flags) in [
        (libc::SIGCHLD, libc::SA_NOCLDSTOP),
        (libc::SIGTERM, 0),
        (libc::SIGUSR1, 0),
    ] {
        // SAFETY: an all-zero sigaction is valid before its fields are set.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler;
        action.sa_flags = libc::SA_RESTART | flags;
        // SAFETY: the handler touches only atomics, errno and write(2).
        let installed = unsafe {
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut())
        };
        if installed == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(read)
}

/// Start the program with this process's environment, directory and stdio,
/// less the variables that delegated it. The loop reaps it by PID, so its
/// child handle is never waited on. The program leads its own process group
/// in the custodian's session: a signal addressed to the custodian's group
/// then reaches only the custodian, which closes the tree in order.
fn start(program: &OsStr, args: &[OsString], scrub: &[String]) -> io::Result<i32> {
    let mut command = std::process::Command::new(program);
    command.args(args).process_group(0);
    for name in scrub {
        command.env_remove(name);
    }
    command
        .spawn()
        .and_then(|child| i32::try_from(child.id()).map_err(io::Error::other))
}

fn detach_stdio() -> io::Result<()> {
    let null = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")?;
    for target in 0..=2 {
        // SAFETY: dup2 replaces one standard descriptor of this process.
        if unsafe { libc::dup2(null.as_raw_fd(), target) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

struct Reaped {
    watched: bool,
    empty: bool,
}

/// Reap every child that has exited, adopted orphans included.
fn reap_children(watched: i32) -> io::Result<Reaped> {
    let mut seen = false;
    loop {
        let mut status = 0;
        // SAFETY: waitpid writes one status word for the child it reaps.
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG | libc::__WALL) };
        if pid > 0 {
            seen |= pid == watched;
            continue;
        }
        if pid == 0 {
            return Ok(Reaped {
                watched: seen,
                empty: false,
            });
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECHILD) => {
                return Ok(Reaped {
                    watched: seen,
                    empty: true,
                })
            }
            Some(libc::EINTR) => {}
            _ => return Err(error),
        }
    }
}

struct LiveTree {
    custodian: i32,
    wake: OwnedFd,
}

impl Tree for LiveTree {
    fn signal(&mut self, signals: &[i32]) {
        if let Ok(table) = crate::writer_process::process_table() {
            let members = tree::subtree(&table, self.custodian);
            tree::signal_members(&mut Kernel, self.custodian, &members, signals);
        }
    }

    fn reap(&mut self) -> bool {
        matches!(reap_children(0), Ok(Reaped { empty: true, .. }))
    }

    fn pause(&mut self, limit: Duration) -> bool {
        let timeout = i32::try_from(limit.as_millis().max(1)).unwrap_or(i32::MAX);
        let mut ready = libc::pollfd {
            fd: self.wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll reads one initialized descriptor entry.
        if unsafe { libc::poll(&mut ready, 1, timeout) } > 0 {
            let mut bytes = [0_u8; 64];
            // SAFETY: the pipe is nonblocking and the buffer is writable.
            while unsafe { libc::read(ready.fd, bytes.as_mut_ptr().cast(), bytes.len()) } > 0 {}
        }
        IMMEDIATE.load(Ordering::SeqCst)
    }
}

struct Kernel;

impl ProcessControl for Kernel {
    type Pin = OwnedFd;

    fn pin(&mut self, pid: i32) -> io::Result<Option<OwnedFd>> {
        super::open_pidfd(pid)
    }

    fn started(&mut self, pid: i32) -> io::Result<Option<u64>> {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => crate::writer_process::parse_stat(pid, &stat)
                .map(|record| Some(record.started))
                .map_err(io::Error::other),
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, pin: &OwnedFd, signal: i32) -> io::Result<bool> {
        super::send_signal(pin, signal)
    }
}
