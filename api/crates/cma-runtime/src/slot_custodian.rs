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
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;

use crate::writer_process::slot_process_group::SlotCloseError;
#[cfg(test)]
use cma_runtime::slot_custody_plan::EXIT_NOT_STARTED;
use cma_runtime::slot_custody_plan::{
    custodian_descriptor, custodian_exit, custodian_failure_status, custodian_not_started,
    custodian_pidfd_gone, custodian_zero_status, CustodianExit,
};
#[cfg(not(test))]
use cma_runtime::slot_custody_plan::{custodian_program, CustodianProgram};
pub(crate) use cma_runtime::slot_custody_plan::{EXIT_CLOSED, EXIT_NOT_EMPTIED};

#[path = "slot_custodian_process.rs"]
mod process;
#[path = "slot_custodian_tree.rs"]
mod tree;

pub(crate) const COMMAND: &str = "--agent-slot-custodian";
const PROGRAM_ENV: &str = "CMA_SLOT_CUSTODIAN_PROGRAM";
const ARGC_ENV: &str = "CMA_SLOT_CUSTODIAN_ARGC";
const ARG_ENV_PREFIX: &str = "CMA_SLOT_CUSTODIAN_ARG_";
/// The Agent program, passed through the environment so that the
/// custodian's own argument list never names it.
struct Delegated {
    program: OsString,
    args: Vec<OsString>,
    /// Variables removed again before the program starts.
    names: Vec<String>,
}

/// The custodian command for one slot. The caller sets the slot's
/// environment and then passes the Agent program to [`delegate`].
pub(crate) fn command() -> io::Result<tokio::process::Command> {
    let mut command = tokio::process::Command::new(executable()?);
    #[cfg(not(test))]
    command.arg(COMMAND);
    // A test binary cannot parse the command; its fixture runs in its place.
    #[cfg(test)]
    command.args([
        "--exact",
        "slot_custodian::tests::slot_custodian_fixture",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
        "-q",
    ]);
    Ok(command)
}

/// The image's pinned supervisor binary. Under a binfmt translator such as
/// Rosetta, `/proc/self/exe` names the translator instead.
// formal: core — Fall back to the current executable only on a missing pinned binary. | slot_custody_plan::custodian_program
#[cfg(not(test))]
fn executable() -> io::Result<std::path::PathBuf> {
    let observed = std::fs::canonicalize(cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM)
        .map_err(|error| (error.kind() as u32, error));
    match custodian_program(observed, io::ErrorKind::NotFound as u32) {
        CustodianProgram::Resolved(program) => Ok(program),
        CustodianProgram::CurrentExecutable => std::env::current_exe(),
        CustodianProgram::Refuse(error) => Err(error),
    }
}

#[cfg(test)]
fn executable() -> io::Result<std::path::PathBuf> {
    std::env::current_exe()
}

/// Pass the Agent program through the environment so that the custodian's
/// own argument list never names it.
pub(crate) fn delegate(command: &mut tokio::process::Command, program: &str, args: &[String]) {
    command
        .env(PROGRAM_ENV, program)
        .env(ARGC_ENV, args.len().to_string());
    for (index, arg) in args.iter().enumerate() {
        command.env(format!("{ARG_ENV_PREFIX}{index}"), arg);
    }
}

/// Runs between fork and exec of a test custodian: keeps the slot's output
/// pipe on descriptor 3 and lets the test harness write into the
/// diagnostics pipe until the fixture restores it.
#[cfg(test)]
pub(crate) fn fixture_stdio() -> io::Result<()> {
    // SAFETY: dup2 is async-signal-safe and replaces only descriptors.
    if unsafe { libc::dup2(1, 3) } == -1 || unsafe { libc::dup2(2, 1) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The supervisor's pin on one custodian, opened before its PID can be
/// reaped and released.
pub(crate) struct CustodianHandle(OwnedFd);

impl CustodianHandle {
    pub(crate) fn open(pid: i32) -> io::Result<Self> {
        open_pidfd(pid)?
            .map(Self)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::ESRCH))
    }

    /// `false` once the custodian has exited.
    pub(crate) fn signal(&self, signal: i32) -> io::Result<bool> {
        send_signal(&self.0, signal)
    }
}

/// In session containment the custodian's wait status alone proves whether
/// any process of the slot remains.
// formal: core — Interpret the exact exit status of the retained custodian. | slot_custody_plan::custodian_exit
pub(crate) fn closed(status: ExitStatus) -> Result<(), SlotCloseError> {
    // signal(7) defines the two signals handled before the program starts.
    match custodian_exit(status.code(), status.signal(), libc::SIGTERM, libc::SIGUSR1) {
        CustodianExit::Closed => Ok(()),
        CustodianExit::NotEmptied => Err(SlotCloseError::NotEmptied),
        CustodianExit::CustodyLost => {
            let detail = format!("agent slot custodian ended with {status}");
            Err(SlotCloseError::CustodyLost(detail))
        }
    }
}

/// The errno of a program the custodian could not start, `Some(0)` when it
/// is unknown, or `None` when the program was started.
// formal: core — Decode the custodian's original pre-launch status range. | slot_custody_plan::custodian_not_started
pub(crate) fn not_started(status: ExitStatus) -> Option<i32> {
    custodian_not_started(status.code())
}

// formal: core — Encode the observed errno only when it fits the original exit range. | slot_custody_plan::custodian_failure_status
fn not_started_status(error: &io::Error) -> i32 {
    custodian_failure_status(error.raw_os_error())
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
// formal: core — Pin the original PID and preserve its checked missing result. | slot_custody_plan::custodian_pidfd_gone
fn open_pidfd(pid: i32) -> io::Result<Option<OwnedFd>> {
    // SAFETY: pidfd_open takes an integer PID and flags and returns a new fd.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    let Some(fd) = custodian_descriptor(fd) else {
        let error = io::Error::last_os_error();
        // pidfd_open(2) reports ESRCH when the PID no longer exists.
        return if custodian_pidfd_gone(error.raw_os_error(), libc::ESRCH) {
            Ok(None)
        } else {
            Err(error)
        };
    };
    // SAFETY: pidfd_open returned a new fd owned by the caller.
    Ok(Some(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// `false` when the pinned process has already exited.
// formal: core — Return the checked result of the signal on the retained descriptor. | slot_custody_plan::custodian_zero_status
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
    // pidfd_send_signal(2) returns zero on success and ESRCH for an exited target.
    if custodian_zero_status(result as isize) {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if custodian_pidfd_gone(error.raw_os_error(), libc::ESRCH) {
        Ok(false)
    } else {
        Err(error)
    }
}

#[cfg(test)]
#[path = "slot_custodian_tests.rs"]
pub(crate) mod tests;
