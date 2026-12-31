//! Reconstruct a closed socket without putting its final pathname in sockaddr_un.
use super::socket_policy::{
    socket_call_succeeded, socket_child_exit_status, socket_cleanup_needed,
    socket_component_allowed, socket_descriptor, socket_fork_branch, socket_next_scratch_attempt,
    socket_parent_is_private, socket_scratch_creation, socket_scratch_unlinked, socket_wait_result,
    ForkedSocket, ScratchCreate, SocketWait, EXISTS, INTERRUPTED, MISSING,
};
use rustix::{
    fs::{renameat_with, RenameFlags},
    net::{addr::SocketAddrArg, SocketAddrUnix},
};
use std::{
    ffi::CString,
    fs::File,
    os::fd::{AsRawFd, FromRawFd},
    os::unix::fs::MetadataExt,
};

const INVALID: &str = "archive source is unavailable, unsupported or changed";
type Result<T> = std::result::Result<T, &'static str>;

const _: () = {
    assert!(EXISTS == libc::EEXIST);
    assert!(INTERRUPTED == libc::EINTR);
    assert!(MISSING == libc::ENOENT);
    assert!(libc::S_IFMT as u32 == 0o170000);
    assert!(libc::S_IFDIR as u32 == 0o040000);
};

// formal: core — Delegate the validated, descriptor-relative spelling to reconstruction. | archive_source::socket_policy::socket_component_allowed
pub fn restore(parent: &File, name: &[u8]) -> Result<()> {
    reconstruct(parent, name, bind_closed)
}

// formal: core — Refuse any unqualified leaf before opening a scratch directory and preserve effect order. | archive_source::socket_policy::socket_component_allowed
fn reconstruct(parent: &File, name: &[u8], bind: impl FnOnce(&File) -> Result<()>) -> Result<()> {
    if !socket_component_allowed(name) {
        return Err(INVALID);
    }
    let name = CString::new(name).map_err(|_| INVALID)?;
    let mut scratch = Scratch::create(parent)?;
    let placed = bind(&scratch.directory).and_then(|()| {
        // The flagged rename fails closed when the platform cannot publish atomically.
        renameat_with(
            &scratch.directory,
            c"s",
            parent,
            name.as_c_str(),
            RenameFlags::NOREPLACE,
        )
        .map_err(|_| INVALID)
    });
    let cleaned = scratch.cleanup();
    placed?;
    cleaned?;
    parent.sync_all().map_err(|_| INVALID)
}

struct Scratch<'a> {
    parent: &'a File,
    name: CString,
    directory: File,
    removed: bool,
}

impl<'a> Scratch<'a> {
    // formal: core — Check the native directory owner, private mode, attempt limit and observed open result. | archive_source::socket_policy::socket_parent_is_private
    fn create(parent: &'a File) -> Result<Self> {
        let metadata = parent.metadata().map_err(|_| INVALID)?;
        if !socket_parent_is_private(metadata.mode(), metadata.uid(), unsafe { libc::geteuid() }) {
            return Err(INVALID);
        }
        let mut attempted = 0;
        while let Some(next) = socket_next_scratch_attempt(attempted) {
            attempted = next;
            let name = CString::new(format!(".cma-socket-{}", uuid::Uuid::new_v4().simple()))
                .map_err(|_| INVALID)?;
            let status = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
            let errno = std::io::Error::last_os_error().raw_os_error();
            match socket_scratch_creation(status, errno) {
                ScratchCreate::Made => {}
                ScratchCreate::Collision => continue,
                ScratchCreate::Failed => return Err(INVALID),
            }
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            let Some(fd) = socket_descriptor(fd) else {
                unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) };
                return Err(INVALID);
            };
            return Ok(Self {
                parent,
                name,
                directory: unsafe { File::from_raw_fd(fd) },
                removed: false,
            });
        }
        Err(INVALID)
    }

    // formal: core — Remove the staged socket before its containing directory, with already-absent socket accepted. | archive_source::socket_policy::socket_scratch_unlinked
    fn cleanup(&mut self) -> Result<()> {
        if !socket_cleanup_needed(self.removed) {
            return Ok(());
        }
        let unlinked = unsafe { libc::unlinkat(self.directory.as_raw_fd(), c"s".as_ptr(), 0) };
        let errno = std::io::Error::last_os_error().raw_os_error();
        if !socket_scratch_unlinked(unlinked, errno) {
            return Err(INVALID);
        }
        if unsafe {
            libc::unlinkat(
                self.parent.as_raw_fd(),
                self.name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        } != 0
        {
            return Err(INVALID);
        }
        self.removed = true;
        Ok(())
    }
}

impl Drop for Scratch<'_> {
    // formal: core — Reuse the checked scratch cleanup during unwinding. | archive_source::socket_policy::socket_scratch_unlinked
    fn drop(&mut self) {
        // Explicit cleanup is checked before success; Drop only covers unwinding.
        let _ = self.cleanup();
    }
}

// formal: core — Bind the short socket in the scratch directory and reap only the exact forked child. | archive_source::socket_policy::socket_wait_result
fn bind_closed(directory: &File) -> Result<()> {
    let directory = directory.as_raw_fd();
    let address = SocketAddrUnix::new(c"s").map_err(|_| INVALID)?;
    // Resolve the borrowed address before fork. The pointer remains valid inside the callback.
    // In the child, the only effects are the same async-signal-safe POSIX calls. The policy
    // functions only test observed integers, so the child never allocates or runs destructors.
    unsafe {
        address.with_sockaddr(|address, length| {
            let pid = match socket_fork_branch(libc::fork()) {
                ForkedSocket::Failed => return Err(INVALID),
                ForkedSocket::Child => {
                    if !socket_call_succeeded(libc::fchdir(directory)) {
                        libc::_exit(1);
                    }
                    let Some(socket) =
                        socket_descriptor(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0))
                    else {
                        libc::_exit(1);
                    };
                    let bound = libc::bind(socket, address.cast(), length);
                    let closed = libc::close(socket);
                    libc::_exit(socket_child_exit_status(bound, closed));
                }
                ForkedSocket::Parent(pid) => pid,
            };
            let mut status = 0;
            loop {
                let reaped = libc::waitpid(pid, &mut status, 0);
                let errno = std::io::Error::last_os_error().raw_os_error();
                match socket_wait_result(pid, reaped, status, errno) {
                    SocketWait::Success => return Ok(()),
                    SocketWait::Retry => continue,
                    SocketWait::Failed => return Err(INVALID),
                }
            }
        })
    }
}

#[cfg(test)]
mod tests;
