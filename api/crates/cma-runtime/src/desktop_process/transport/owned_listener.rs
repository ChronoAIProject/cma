use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::FromRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use cma_runtime::desktop_process_identity::{
    desktop_peer_pid, desktop_process_stamp, desktop_socket_current, desktop_socket_peer,
};
use cma_runtime::desktop_transport_plan::{
    listener_descriptor, listener_open_flags, listener_peer_observed, listener_socket_mode,
};
use tokio::net::UnixStream;

pub(in crate::desktop_process) struct OwnedListener {
    path: PathBuf,
    leader: i32,
    peer: (i32, u64),
    // Pin the original socket inode even if the launcher unlinks the pathname.
    file: File,
}

impl OwnedListener {
    // formal: core — Retain the opened descriptor and discover the peer through it. | desktop_transport_plan::listener_socket_mode
    pub(super) async fn discover(path: &Path, leader: i32) -> io::Result<(Self, UnixStream)> {
        Self::discover_pinned(path, leader, pin_socket(path)?).await
    }

    // formal: core — Require the pinned file to be a socket before connecting to its peer. | desktop_transport_plan::listener_socket_mode
    async fn discover_pinned(
        path: &Path,
        leader: i32,
        file: File,
    ) -> io::Result<(Self, UnixStream)> {
        // stat(2) defines S_IFMT and S_IFSOCK as the file type mask and socket type.
        if !listener_socket_mode(file.metadata()?.mode(), libc::S_IFMT, libc::S_IFSOCK) {
            return Err(unowned());
        }
        let stream = connect_pinned(&file).await?;
        let peer = peer_in_session(&stream, leader)?;
        let listener = Self {
            path: path.into(),
            leader,
            peer,
            file,
        };
        listener.check_path()?;
        Ok((listener, stream))
    }

    // formal: core — Check the visible path on both sides of the pinned connection and apply the observed peer check. | desktop_process_identity::desktop_socket_peer
    pub(super) async fn connect(&self) -> io::Result<UnixStream> {
        self.check_path()?;
        let stream = connect_pinned(&self.file).await?;
        if !desktop_socket_peer(self.peer, peer_in_session(&stream, self.leader)?) {
            return Err(unowned());
        }
        self.check_path()?;
        Ok(stream)
    }

    // formal: core — Use the retained socket descriptor to construct its endpoint. | desktop_transport_plan::descriptor_endpoint
    pub(super) fn pinned_endpoint(&self) -> String {
        super::token_map::endpoint(&self.file)
    }

    // formal: core — Check the visible path and apply the observed peer start time. | desktop_process_identity::desktop_process_stamp
    pub(super) fn check_current(&self) -> io::Result<()> {
        self.check_path()?;
        let observed = super::super::guardian::peer_start_ticks(self.peer.0, self.leader);
        if desktop_process_stamp(self.peer, observed).is_none() {
            return Err(unowned());
        }
        Ok(())
    }

    // formal: core — Compare the visible and pinned socket metadata with the checked identity. | desktop_process_identity::desktop_socket_current
    fn check_path(&self) -> io::Result<()> {
        let current = self.path.symlink_metadata()?;
        let pinned = self.file.metadata()?;
        if desktop_socket_current(
            listener_socket_mode(current.mode(), libc::S_IFMT, libc::S_IFSOCK),
            (current.dev(), current.ino()),
            (pinned.dev(), pinned.ino()),
        ) {
            Ok(())
        } else {
            Err(unowned())
        }
    }
}

// formal: core — Connect to the exact endpoint of the retained descriptor. | desktop_transport_plan::descriptor_endpoint
async fn connect_pinned(file: &File) -> io::Result<UnixStream> {
    // Inspect the peer reached through the same inode retained by this
    // descriptor. The visible pathname is checked only for displacement.
    UnixStream::connect(super::token_map::endpoint(file)).await
}

// formal: core — Open the socket without following links and transfer the successful descriptor. | desktop_transport_plan::listener_descriptor
fn pin_socket(path: &Path) -> io::Result<File> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // OpenOptions strips the access-mode bits from custom flags. On musl,
    // O_ACCMODE includes O_PATH, which an open on a socket inode requires.
    // open(2) defines O_PATH, O_NOFOLLOW and O_CLOEXEC for this descriptor.
    let flags = listener_open_flags(libc::O_PATH, libc::O_NOFOLLOW, libc::O_CLOEXEC);
    let observed = unsafe { libc::open(path.as_ptr(), flags) };
    let fd = listener_descriptor(observed).ok_or_else(io::Error::last_os_error)?;
    // The descriptor is newly opened and owned exclusively by this File.
    Ok(unsafe { File::from_raw_fd(fd) })
}

// formal: core — Read the connected peer credential, select its checked PID, and observe that session. | desktop_process_identity::desktop_peer_pid
fn peer_in_session(stream: &UnixStream, leader: i32) -> io::Result<(i32, u64)> {
    let peer = desktop_peer_pid(stream.peer_cred()?.pid()).ok_or_else(unowned)?;
    // The guardian creates this session before launching any desktop process
    // and retains its managed PID until the generation has been invalidated.
    let ticks = super::super::guardian::peer_start_ticks(peer, leader);
    listener_peer_observed(peer, ticks).ok_or_else(unowned)
}

// formal: no decision — Construct the fixed listener identity error.
fn unowned() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "desktop listener identity changed",
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use tokio::net::UnixListener;

    use super::*;
    use crate::desktop_process::{transport::token_map, GenerationDirectory};

    #[tokio::test]
    async fn desktop_discovery_reconnect_and_token_map_use_the_pinned_socket() {
        let files = GenerationDirectory::create().unwrap();
        let current = files.path.join("display.sock");
        let displaced = files.path.join("rfb.sock");
        let original = UnixListener::bind(&current).unwrap();
        let leader = unsafe { libc::getsid(0) };

        let pin = pin_socket(&current).unwrap();
        std::fs::rename(&current, &displaced).unwrap();
        let replacement = UnixListener::bind(&current).unwrap();
        assert!(OwnedListener::discover_pinned(&current, leader, pin)
            .await
            .is_err());
        // Discovery reached the pinned socket and then rejected displacement.
        accepted(&original).await;
        no_connection(&replacement).await;
        std::fs::remove_file(&current).unwrap();
        std::fs::rename(&displaced, &current).unwrap();

        let (owned, discovery) = OwnedListener::discover(&current, leader).await.unwrap();
        accepted(&original).await;
        drop(discovery);
        token_map::seal(&files.token_map, "fixture", &owned.pinned_endpoint()).unwrap();
        let map = std::fs::read_to_string(token_map::endpoint(&files.token_map)).unwrap();
        let destination = map
            .trim_end()
            .strip_prefix("fixture: unix_socket:")
            .unwrap();

        std::fs::rename(&current, &displaced).unwrap();
        let replacement = UnixListener::bind(&current).unwrap();
        assert!(owned.connect().await.is_err());
        let pinned = connect_pinned(&owned.file).await.unwrap();
        assert_eq!(peer_in_session(&pinned, leader).unwrap(), owned.peer);
        accepted(&original).await;
        let published = UnixStream::connect(destination).await.unwrap();
        assert_eq!(peer_in_session(&published, leader).unwrap(), owned.peer);
        accepted(&original).await;
        no_connection(&replacement).await;
    }

    async fn accepted(listener: &UnixListener) {
        tokio::time::timeout(Duration::from_secs(1), listener.accept())
            .await
            .unwrap()
            .unwrap();
    }

    async fn no_connection(listener: &UnixListener) {
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
    }
}
