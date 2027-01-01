use std::collections::BTreeMap;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cma_runtime_wire::runtime_bootstrap::{valid_pod_uid, RUNTIME_BOOTSTRAP_SOCKET};

const CONNECT_RETRY_INTERVAL: Duration = Duration::from_millis(5);
const CONNECT_RETRY_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct BoundParts {
    pub(super) listener: std::os::unix::net::UnixListener,
    pub(super) path: PathBuf,
    pub(super) inode: u64,
    pub(super) pod_uid: String,
    pub(super) base: BTreeMap<String, String>,
}

pub(crate) struct BoundAssignmentSocket {
    parts: Option<BoundParts>,
}

impl BoundAssignmentSocket {
    pub(super) fn into_parts(mut self) -> Result<BoundParts, String> {
        self.parts
            .take()
            .ok_or_else(|| "runtime assignment socket is unavailable".into())
    }
}

impl Drop for BoundAssignmentSocket {
    fn drop(&mut self) {
        let Some(parts) = self.parts.take() else {
            return;
        };
        if std::fs::symlink_metadata(&parts.path).is_ok_and(|m| m.ino() == parts.inode) {
            let _ = std::fs::remove_file(&parts.path);
        }
    }
}

pub(super) fn socket_path() -> PathBuf {
    std::env::var_os("CHRONO_RUNTIME_BOOTSTRAP_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(RUNTIME_BOOTSTRAP_SOCKET))
}

pub(crate) fn bind_assignment_socket() -> Result<BoundAssignmentSocket, String> {
    let pod_uid =
        std::env::var("CHRONO_RUNTIME_POD_UID").map_err(|_| "runtime Pod UID is absent")?;
    bind_socket(socket_path(), pod_uid, std::env::vars().collect())
}

pub(super) fn bind_socket(
    path: PathBuf,
    pod_uid: String,
    base: BTreeMap<String, String>,
) -> Result<BoundAssignmentSocket, String> {
    if !valid_pod_uid(&pod_uid)
        || !path.is_absolute()
        || path.components().any(|p| {
            matches!(
                p,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
        || base.contains_key("CHRONO_RUNTIME_CONTROL_TOKEN")
        || base.contains_key("CHRONO_SANDBOX_ID")
    {
        return Err("invalid unassigned runtime configuration".into());
    }
    prepare_socket(&path)?;
    let listener = std::os::unix::net::UnixListener::bind(&path)
        .map_err(|_| "cannot bind runtime assignment socket")?;
    if listener
        .set_nonblocking(true)
        .and_then(|()| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)))
        .is_err()
    {
        let _ = std::fs::remove_file(&path);
        return Err("cannot protect runtime assignment socket".into());
    }
    let inode = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata.ino(),
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            return Err("cannot inspect runtime assignment socket".into());
        }
    };
    Ok(BoundAssignmentSocket {
        parts: Some(BoundParts {
            listener,
            path,
            inode,
            pod_uid,
            base,
        }),
    })
}

fn prepare_socket(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or("invalid runtime assignment directory")?;
    if !parent.is_dir() {
        std::fs::create_dir_all(parent)
            .map_err(|_| "cannot prepare runtime assignment directory")?;
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_socket() || metadata.uid() != unsafe { libc::geteuid() } {
                return Err("runtime assignment path is not an owned socket".into());
            }
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(_) => return Err("runtime assignment socket is already serving".into()),
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(path)
                        .map_err(|_| "cannot remove stale runtime assignment socket")?;
                }
                Err(_) => return Err("runtime assignment socket is unavailable".into()),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("cannot inspect runtime assignment path".into()),
    }
    Ok(())
}

pub(super) fn read_stdin_bounded(limit: usize, timeout: Duration) -> Result<Vec<u8>, &'static str> {
    let deadline = Instant::now() + timeout;
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let Some(remaining) = deadline
            .checked_duration_since(Instant::now())
            .filter(|remaining| !remaining.is_zero())
        else {
            return Err("runtime assignment input timed out");
        };
        let timeout_ms =
            i32::try_from(remaining.as_millis().clamp(1, i32::MAX as u128)).unwrap_or(i32::MAX);
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err("cannot read runtime assignment");
        }
        if ready == 0 {
            return Err("runtime assignment input timed out");
        }
        if pfd.revents & libc::POLLNVAL != 0 {
            return Err("cannot read runtime assignment");
        }
        let read =
            unsafe { libc::read(libc::STDIN_FILENO, chunk.as_mut_ptr().cast(), chunk.len()) };
        if read < 0 {
            if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err("cannot read runtime assignment");
        }
        if read == 0 {
            return Ok(bytes);
        }
        let read = usize::try_from(read).unwrap_or(0);
        if bytes.len().saturating_add(read) > limit {
            return Err("runtime assignment exceeds its bound");
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
}

pub(super) fn exchange_assignment_sync(
    path: &Path,
    payload: &[u8],
    reply_limit: usize,
    io_timeout: Duration,
) -> Result<Vec<u8>, &'static str> {
    let total_deadline = Instant::now() + io_timeout;
    let connect_deadline = (Instant::now() + CONNECT_RETRY_TIMEOUT).min(total_deadline);
    let mut stream = connect_with_retry(path, connect_deadline)?;
    let remaining = remaining_until(total_deadline)?;
    stream
        .set_write_timeout(Some(remaining))
        .map_err(|_| "cannot send runtime assignment")?;
    stream.write_all(payload).map_err(|error| {
        if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) {
            "runtime assignment timed out"
        } else {
            "cannot send runtime assignment"
        }
    })?;
    // On Darwin the peer can close its write side before a later socket option
    // call, even though the reply remains buffered. Poll reads against the
    // original deadline instead of changing the read timeout on that socket.
    stream
        .set_nonblocking(true)
        .map_err(|_| "cannot read runtime assignment")?;
    stream
        .shutdown(Shutdown::Write)
        .map_err(|_| "cannot finish runtime assignment input")?;
    let mut reply = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let remaining = remaining_until(total_deadline)?;
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(reply),
            Ok(read) => {
                if reply.len().saturating_add(read) > reply_limit {
                    return Err("runtime assignment exceeds its bound");
                }
                reply.extend_from_slice(&chunk[..read]);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                let timeout_ms =
                    i32::try_from(remaining.as_millis().clamp(1, i32::MAX as u128))
                        .unwrap_or(i32::MAX);
                let mut descriptor = libc::pollfd {
                    fd: stream.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                let ready = unsafe { libc::poll(&mut descriptor, 1, timeout_ms) };
                if ready < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted
                    || descriptor.revents & libc::POLLNVAL != 0
                {
                    return Err("cannot read runtime assignment");
                }
            }
            Err(error) if error.kind() == ErrorKind::TimedOut => {
                return Err("runtime assignment timed out");
            }
            Err(_) => return Err("cannot read runtime assignment"),
        }
    }
}

fn connect_with_retry(path: &Path, deadline: Instant) -> Result<UnixStream, &'static str> {
    loop {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                ) =>
            {
                let Some(remaining) = deadline
                    .checked_duration_since(Instant::now())
                    .filter(|remaining| !remaining.is_zero())
                else {
                    return Err("runtime assignment socket is unavailable");
                };
                std::thread::sleep(remaining.min(CONNECT_RETRY_INTERVAL));
            }
            Err(_) => return Err("runtime assignment socket is unavailable"),
        }
    }
}

fn remaining_until(deadline: Instant) -> Result<Duration, &'static str> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
        .ok_or("runtime assignment timed out")
}
