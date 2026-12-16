//! Catch TERM before the runtime or its assignment socket exists.
use std::io;
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::sync::atomic::{AtomicI32, Ordering};

const STARTING: i32 = -1;
const RECEIVED: i32 = -2;
static WAKE_FD: AtomicI32 = AtomicI32::new(STARTING);

extern "C" fn receive(_: libc::c_int) {
    let fd = WAKE_FD.swap(RECEIVED, Ordering::AcqRel);
    if fd >= 0 {
        // Exactly one delivery owns this socket end. close is async-signal-safe
        // and wakes the reader with EOF even if it has not started waiting.
        unsafe { libc::close(fd) };
    }
}

pub(crate) fn install() -> io::Result<libc::sigaction> {
    // Install before argument decoding, with no allocation, fd or Tokio driver.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = receive as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        let mut previous = std::mem::MaybeUninit::uninit();
        if libc::sigaction(libc::SIGTERM, &action, previous.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(previous.assume_init())
    }
}

pub(crate) fn received() -> bool {
    WAKE_FD.load(Ordering::Acquire) == RECEIVED
}

pub(crate) fn restore_for_command(previous: &libc::sigaction) -> io::Result<()> {
    // Still single-threaded. Give non-serving tools their inherited disposition
    // and redeliver any TERM caught while deciding which command to run.
    unsafe {
        if libc::sigaction(libc::SIGTERM, previous, std::ptr::null_mut()) != 0
            || (received() && libc::raise(libc::SIGTERM) != 0)
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(crate) fn listener() -> io::Result<tokio::net::UnixStream> {
    let (reader, writer) = std::os::unix::net::UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    let reader = tokio::net::UnixStream::from_std(reader)?;
    let fd = writer.into_raw_fd();
    if WAKE_FD
        .compare_exchange(STARTING, fd, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        // TERM already arrived. Publish EOF immediately.
        drop(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    Ok(reader)
}
