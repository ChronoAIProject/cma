//! Each running Agent slot has its own Linux subreaper.
//!
//! The supervisor starts this process as the leader of the slot's session.
//! It starts the Agent program, adopts every process that program detaches,
//! and exits 0 only once no descendant remains. Stop therefore needs only
//! this process's exit status, never a search of the PID namespace.
//!
//! SIGTERM closes the tree: SIGCONT and SIGTERM to every descendant, a grace
//! period, then SIGKILL rounds until no child remains. SIGUSR1 closes it
//! without the grace period. The program's exit closes it the same way.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

#[path = "slot_custodian_process.rs"]
mod process;
#[path = "slot_custodian_tree.rs"]
mod tree;

pub(crate) const COMMAND: &str = "--agent-slot-custodian";
const PROGRAM_ENV: &str = "CMA_SLOT_CUSTODIAN_PROGRAM";
const ARGC_ENV: &str = "CMA_SLOT_CUSTODIAN_ARGC";
const ARG_ENV_PREFIX: &str = "CMA_SLOT_CUSTODIAN_ARG_";
/// No descendant remains, including when the program could not start.
pub(crate) const EXIT_CLOSED: i32 = 0;
/// The close bound passed while a descendant still existed.
pub(crate) const EXIT_NOT_EMPTIED: i32 = 70;

/// The Agent program, passed through the environment so that the
/// custodian's own argument list never names it.
struct Delegated {
    program: OsString,
    args: Vec<OsString>,
    /// Variables removed again before the program starts.
    names: Vec<String>,
}

/// Entry point of the custodian command; returns its exit status.
pub(crate) fn run_command() -> i32 {
    match delegated() {
        Ok(delegated) => process::run(&delegated.program, &delegated.args, &delegated.names),
        Err(error) => {
            eprintln!("agent slot custodian: {error}");
            EXIT_CLOSED
        }
    }
}

fn delegated() -> Result<Delegated, String> {
    let program = std::env::var_os(PROGRAM_ENV).ok_or("agent slot program is missing")?;
    let count = std::env::var(ARGC_ENV)
        .ok()
        .and_then(|count| count.parse::<usize>().ok())
        .ok_or("agent slot argument count is missing")?;
    let mut names = vec![PROGRAM_ENV.to_owned(), ARGC_ENV.to_owned()];
    let mut args = Vec::new();
    for index in 0..count {
        let name = format!("{ARG_ENV_PREFIX}{index}");
        let arg = std::env::var_os(&name)
            .ok_or_else(|| format!("agent slot argument {index} is missing"))?;
        args.push(arg);
        names.push(name);
    }
    Ok(Delegated {
        program,
        args,
        names,
    })
}

/// `None` when no process holds `pid`.
fn open_pidfd(pid: i32) -> io::Result<Option<OwnedFd>> {
    // SAFETY: pidfd_open takes an integer PID and flags and returns a new fd.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if fd < 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ESRCH) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    // SAFETY: pidfd_open returned a new fd owned by the caller.
    Ok(Some(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// `false` when the pinned process has already exited.
fn send_signal(pidfd: &OwnedFd, signal: i32) -> io::Result<bool> {
    // SAFETY: the open fd identifies one process. No siginfo payload is sent.
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(false)
    } else {
        Err(error)
    }
}

#[cfg(test)]
#[path = "slot_custodian_tests.rs"]
mod tests;
