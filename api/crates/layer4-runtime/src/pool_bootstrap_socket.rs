use std::collections::BTreeMap;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use layer3_adapter::runtime_bootstrap::{valid_pod_uid, RUNTIME_BOOTSTRAP_SOCKET};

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
