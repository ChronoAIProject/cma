//! Isolate owned directories before reclaiming them outside the mutation reply.
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use layer3_adapter::wire::v4::{RemoveWorkspacePayload, RemoveWorkspaceReceipt, StopAgentReceipt};
use layer3_adapter::AgentSlot;
use sha2::{Digest, Sha256};

use crate::failure::{Result, RuntimeError};
use crate::{fs_durability, paths};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnedPath {
    relative: PathBuf,
    device: u64,
    inode: u64,
}

#[derive(Debug)]
pub(crate) struct TrashMove {
    pub(crate) path: PathBuf,
    pub(crate) elapsed: Duration,
}

/// The admitted inventory is immutable. Every owned slot must produce its
/// exact process-zero receipt before the fenced publisher can expose absence.
pub(crate) struct PendingRemoval {
    request: RemoveWorkspacePayload,
    remaining: BTreeSet<AgentSlot>,
}

impl PendingRemoval {
    pub(crate) fn new(
        request: RemoveWorkspacePayload,
        remaining: BTreeSet<AgentSlot>,
    ) -> Result<Self> {
        let requested = request.agent_slots.iter().cloned().collect::<BTreeSet<_>>();
        if request.agent_slots.len() != requested.len() || requested != remaining {
            return Err(finality_unconfirmed());
        }
        Ok(Self { request, remaining })
    }

    pub(crate) fn confirm(&mut self, receipt: StopAgentReceipt) -> Result<()> {
        if receipt.rt_op_id != self.request.rt_op_id || receipt.live_processes != 0 {
            return Err(finality_unconfirmed());
        }
        self.confirm_absent(&receipt.slot)
    }

    /// Called only after the durable ledger confirms exact slot-lineage absence.
    pub(crate) fn confirm_absent(&mut self, slot: &AgentSlot) -> Result<()> {
        if !self.remaining.remove(slot) {
            return Err(finality_unconfirmed());
        }
        Ok(())
    }

    pub(crate) fn publish(self, home: &Path) -> Result<RemoveWorkspaceReceipt> {
        if !self.remaining.is_empty() {
            return Err(finality_unconfirmed());
        }
        remove_workspace(home, &self.request)
    }
}

fn finality_unconfirmed() -> RuntimeError {
    RuntimeError::unavailable(
        "workspace_child_finality_unconfirmed",
        "workspace removal requires all owned child processes to be joined",
    )
}

impl OwnedPath {
    /// The caller holds the resource's writer guard and has verified its lineage.
    pub(crate) fn capture(home: &Path, path: &Path) -> Result<Self> {
        let relative = path.strip_prefix(home).map_err(|_| unsafe_path())?;
        let relative =
            paths::safe_relative(relative.to_str().ok_or_else(unsafe_path)?, "owned path")?;
        if relative.starts_with(".trash") {
            return Err(unsafe_path());
        }
        let metadata = checked_directory(home, &relative)?;
        Ok(Self {
            relative,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    pub(super) fn matches(&self, metadata: &fs::Metadata) -> bool {
        metadata.is_dir() && metadata.dev() == self.device && metadata.ino() == self.inode
    }
}

/// The parent mutation must already have fenced child admissions and joined
/// every owned child process. This call is the physical publication callback.
pub(crate) fn remove_workspace(
    home: &Path,
    request: &RemoveWorkspacePayload,
) -> Result<RemoveWorkspaceReceipt> {
    paths::safe_component(&request.workspace_id, "workspace ID")?;
    paths::safe_component(&request.name, "workspace name")?;
    if request.rt_op_id.len() != 64
        || !request
            .rt_op_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(unsafe_path());
    }
    let path = home.join(&request.name);
    let receipt = RemoveWorkspaceReceipt {
        rt_op_id: request.rt_op_id.clone(),
        workspace_id: request.workspace_id.clone(),
    };
    match crate::workspace_removal_paths::inspect_live(home, &request.workspace_id, &request.name)?
    {
        crate::workspace_removal_paths::Presence::Absent
        | crate::workspace_removal_paths::Presence::Successor => {
            // Repair both parent syncs when the previous attempt lost its
            // reply after the rename (the sweeper may have reclaimed it).
            sync_move_parents(home, home)?;
            Ok(receipt)
        }
        crate::workspace_removal_paths::Presence::Original => {
            let target = OwnedPath::capture(home, &path)?;
            atomic_move_to_trash(home, &target, &request.rt_op_id)?;
            Ok(receipt)
        }
    }
}

pub(super) fn sync_move_parents(home: &Path, source_parent: &Path) -> Result<()> {
    fs_durability::sync_directory(source_parent).map_err(io_error)?;
    fs_durability::sync_directory(&trash_root(home)?).map_err(io_error)
}

pub(crate) fn atomic_move_to_trash(
    home: &Path,
    target: &OwnedPath,
    operation_id: &str,
) -> Result<TrashMove> {
    paths::safe_component(operation_id, "trash operation ID")?;
    let start = Instant::now();
    let root = trash_root(home)?;
    let source = home.join(&target.relative);
    let digest = Sha256::digest(target.relative.as_os_str().as_encoded_bytes());
    let destination = root.join(format!(
        "{operation_id}-{digest:x}-{:x}-{:x}",
        target.device, target.inode
    ));
    match fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            if !target.matches(&metadata)
                || fs::symlink_metadata(&source).is_ok_and(|metadata| target.matches(&metadata))
            {
                return Err(unsafe_path());
            }
            fs_durability::sync_parent(&source).map_err(io_error)?;
            fs_durability::sync_directory(&root).map_err(io_error)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let actual = checked_directory(home, &target.relative)?;
            if !target.matches(&actual) {
                return Err(unsafe_path());
            }
            fs_durability::rename_noreplace(&source, &destination).map_err(io_error)?;
        }
        Err(error) => return Err(io_error(error)),
    }
    let elapsed = start.elapsed();
    tracing::debug!(
        event = "trash_transition",
        operation_id,
        device = target.device,
        inode = target.inode,
        elapsed_ms = elapsed.as_millis(),
        "owned directory isolated for reclamation"
    );
    Ok(TrashMove {
        path: destination,
        elapsed,
    })
}

/// Keep the cursor between bounded passes so a suspect entry cannot starve
/// valid isolated directories later in the traversal.
#[derive(Default)]
pub(crate) struct SweepCursor {
    entries: Option<fs::ReadDir>,
}

impl SweepCursor {
    pub(crate) fn sweep(&mut self, home: &Path, maximum: usize) -> Result<usize> {
        let root = trash_root(home)?;
        if self.entries.is_none() {
            self.entries = Some(fs::read_dir(&root).map_err(io_error)?);
        }
        let mut reclaimed = 0;
        for _ in 0..maximum {
            let Some(entry) = self.entries.as_mut().expect("cursor initialized").next() else {
                self.entries = None;
                break;
            };
            match entry
                .map_err(io_error)
                .and_then(|entry| reclaim_entry(&root, entry))
            {
                Ok(()) => reclaimed += 1,
                Err(error) => tracing::warn!(code = error.code, "isolated trash entry refused"),
            }
        }
        Ok(reclaimed)
    }
}

fn reclaim_entry(root: &Path, entry: fs::DirEntry) -> Result<()> {
    let name = entry.file_name();
    let name = name.to_str().ok_or_else(unsafe_path)?;
    let mut fields = name.rsplitn(4, '-');
    let number = |value: Option<&str>| value.and_then(|part| u64::from_str_radix(part, 16).ok());
    let inode = number(fields.next()).ok_or_else(unsafe_path)?;
    let device = number(fields.next()).ok_or_else(unsafe_path)?;
    let digest = fields.next().ok_or_else(unsafe_path)?;
    let operation = fields.next().ok_or_else(unsafe_path)?;
    paths::safe_component(operation, "trash operation ID")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(unsafe_path());
    }
    let path = entry.path();
    let metadata = fs::symlink_metadata(&path).map_err(io_error)?;
    let mount = fs_durability::mount_identity(root).map_err(io_error)?;
    if !metadata.is_dir()
        || metadata.dev() != device
        || metadata.ino() != inode
        || fs_durability::mount_identity(&path).map_err(io_error)? != mount
    {
        return Err(unsafe_path());
    }
    validate_tree(&path, device, mount)?;
    fs_durability::remove_dir_all(&path).map_err(io_error)?;
    tracing::debug!(
        event = "trash_transition",
        operation_id = operation,
        device,
        inode,
        outcome = "reclaimed",
        "isolated directory reclaimed"
    );
    Ok(())
}

#[cfg(test)]
pub(crate) async fn sweep_once(home: PathBuf, maximum: usize) -> Result<usize> {
    tokio::task::spawn_blocking(move || SweepCursor::default().sweep(&home, maximum))
        .await
        .map_err(|_| {
            RuntimeError::unavailable("workspace_trash_unavailable", "trash worker stopped")
        })?
}

/// Each pass joins the blocking work before scheduling another.
pub(crate) async fn run_sweeper(home: PathBuf, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    const BATCH_SIZE: usize = 8;
    let mut cursor = SweepCursor::default();
    loop {
        if *shutdown.borrow() {
            break;
        }
        let path = home.clone();
        match tokio::task::spawn_blocking(move || {
            let result = cursor.sweep(&path, BATCH_SIZE);
            (cursor, result)
        })
        .await
        {
            Ok((next, result)) => {
                cursor = next;
                match result {
                    Ok(reclaimed) => tracing::debug!(reclaimed, "workspace trash sweep completed"),
                    Err(error) => tracing::warn!(code = error.code, "workspace trash sweep failed"),
                }
            }
            Err(error) => {
                tracing::error!(%error, "workspace trash blocking task stopped");
                break;
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(1)) => {},
            result = shutdown.changed() => {
                if result.is_err() || *shutdown.borrow() { break; }
            }
        }
    }
}

fn trash_root(home: &Path) -> Result<PathBuf> {
    if !fs::symlink_metadata(home).map_err(io_error)?.is_dir() {
        return Err(unsafe_path());
    }
    let root = home.join(".trash");
    match fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match fs_durability::create_dir(&root) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io_error(error)),
            }
        }
        Err(error) => return Err(io_error(error)),
        Ok(_) => {}
    }
    checked_directory(home, Path::new(".trash"))?;
    Ok(root)
}

fn checked_directory(home: &Path, relative: &Path) -> Result<fs::Metadata> {
    let home_metadata = fs::symlink_metadata(home).map_err(io_error)?;
    if !home_metadata.is_dir() {
        return Err(unsafe_path());
    }
    let mut actual = home_metadata;
    let mut path = home.to_path_buf();
    let device = actual.dev();
    let mount = fs_durability::mount_identity(home).map_err(io_error)?;
    for part in relative.components() {
        if !matches!(part, std::path::Component::Normal(_)) {
            return Err(unsafe_path());
        }
        path.push(part);
        actual = fs::symlink_metadata(&path).map_err(io_error)?;
        if !actual.is_dir()
            || actual.dev() != device
            || fs_durability::mount_identity(&path).map_err(io_error)? != mount
        {
            return Err(unsafe_path());
        }
    }
    Ok(actual)
}

fn validate_tree(path: &Path, device: u64, mount: u64) -> Result<()> {
    let mut pending = vec![path.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(io_error)?;
            if metadata.dev() != device
                || fs_durability::mount_identity(&entry.path()).map_err(io_error)? != mount
            {
                return Err(unsafe_path());
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

fn unsafe_path() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_trash_identity_changed",
        "trash requires the exact owned directory on the home filesystem",
    )
}

fn io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_trash_unavailable", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn v4_workspace_old_trash_sweep_preserves_recreated_namesake() {
        let home = std::env::temp_dir().join(format!("cma-trash-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let live = home.join("workspace");
        fs::create_dir(&live).unwrap();
        fs::create_dir_all(live.join(".git/info")).unwrap();
        fs::write(live.join(".git/info/cma-workspace-id"), "original").unwrap();
        fs::write(live.join("old"), b"old").unwrap();
        let target = OwnedPath::capture(&home, &live).unwrap();
        let op = "a".repeat(64);
        let request = RemoveWorkspacePayload {
            rt_op_id: op.clone(),
            workspace_id: "original".into(),
            name: "workspace".into(),
            agent_slots: vec![],
        };
        let receipt = remove_workspace(&home, &request).unwrap();
        assert_eq!(receipt.rt_op_id, op);
        assert_eq!(receipt.workspace_id, "original");
        let moved = atomic_move_to_trash(&home, &target, &op).unwrap();
        assert!(!live.exists());
        assert!(moved.path.exists());
        assert!(moved.elapsed < Duration::from_secs(5));
        fs::create_dir(&live).unwrap();
        fs::create_dir_all(live.join(".git/info")).unwrap();
        fs::write(live.join(".git/info/cma-workspace-id"), "successor").unwrap();
        fs::write(live.join("new"), b"new").unwrap();
        assert_eq!(remove_workspace(&home, &request).unwrap(), receipt);
        assert_eq!(
            atomic_move_to_trash(&home, &target, &op).unwrap().path,
            moved.path
        );
        assert_eq!(sweep_once(home.clone(), 1).await.unwrap(), 1);
        assert!(!moved.path.exists());
        assert_eq!(fs::read(live.join("new")).unwrap(), b"new");
        assert_eq!(remove_workspace(&home, &request).unwrap(), receipt);
        assert_eq!(
            fs::read(live.join(".git/info/cma-workspace-id")).unwrap(),
            b"successor"
        );
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn v4_trash_rejects_wrong_identity_symlink_and_cross_device() {
        let home = std::env::temp_dir().join(format!("cma-trash-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let live = home.join("workspace");
        fs::create_dir(&live).unwrap();
        fs::write(live.join("original"), b"preserved").unwrap();
        let original = OwnedPath::capture(&home, &live).unwrap();
        let mut target = original.clone();
        target.inode = target.inode.wrapping_add(1);
        assert!(atomic_move_to_trash(&home, &target, "operation").is_err());
        target = original;
        target.device = target.device.wrapping_add(1);
        assert!(atomic_move_to_trash(&home, &target, "operation").is_err());
        std::os::unix::fs::symlink(&live, home.join("alias")).unwrap();
        assert!(OwnedPath::capture(&home, &home.join("alias")).is_err());
        assert!(live.is_dir());
        assert_eq!(fs::read(live.join("original")).unwrap(), b"preserved");
        fs::remove_dir_all(home).unwrap();
    }

    #[tokio::test]
    async fn v4_trash_sweeper_cannot_remove_immediate_namesake() {
        let home = std::env::temp_dir().join(format!("cma-trash-worker-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let live = home.join("resource");
        fs::create_dir(&live).unwrap();
        let target = OwnedPath::capture(&home, &live).unwrap();
        let moved = atomic_move_to_trash(&home, &target, &"b".repeat(64)).unwrap();
        fs::create_dir(&live).unwrap();
        fs::write(live.join("successor"), b"retained").unwrap();
        let (shutdown, receiver) = tokio::sync::watch::channel(false);
        let worker = tokio::spawn(run_sweeper(home.clone(), receiver));
        tokio::time::timeout(Duration::from_secs(5), async {
            while moved.path.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        shutdown.send(true).unwrap();
        worker.await.unwrap();
        assert_eq!(fs::read(live.join("successor")).unwrap(), b"retained");
        fs::remove_dir_all(home).unwrap();
    }
    #[test]
    fn v4_trash_invalid_entry_does_not_starve_later_batches() {
        let home = std::env::temp_dir().join(format!("cma-trash-batches-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let suspect = trash_root(&home).unwrap().join("invalid");
        fs::create_dir(&suspect).unwrap();
        fs::write(suspect.join("retained"), b"suspect").unwrap();
        let mut moved = Vec::new();
        for index in 0..7 {
            let path = home.join(format!("resource-{index}"));
            fs::create_dir(&path).unwrap();
            let owned = OwnedPath::capture(&home, &path).unwrap();
            moved.push(
                atomic_move_to_trash(&home, &owned, &"c".repeat(64))
                    .unwrap()
                    .path,
            );
        }
        let mut cursor = SweepCursor::default();
        let mut total = 0;
        for _ in 0..8 {
            let count = cursor.sweep(&home, 2).unwrap();
            assert!(count <= 2);
            total += count;
        }
        assert_eq!(total, 7);
        assert!(moved.iter().all(|path| !path.exists()));
        assert_eq!(fs::read(suspect.join("retained")).unwrap(), b"suspect");
        fs::remove_dir_all(home).unwrap();
    }
}
