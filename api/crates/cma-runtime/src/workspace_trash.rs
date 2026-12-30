//! Isolate owned directories before reclaiming them outside the mutation reply.
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cma_runtime::discard::{children_joined, removal_inventory, stop_evidence, trash_identity};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{
    RemoveWorkspacePayload, RemoveWorkspaceReceipt, StopAgentReceipt,
};

use crate::failure::{Result, RuntimeError};
pub(crate) use crate::workspace_journal::run_sweeper;
#[cfg(test)]
pub(crate) use crate::workspace_journal::SweepCursor;
use crate::workspace_journal::{
    has_reclaim_authorization, reclaim_path, shared_move_lock, SharedMove,
};
use crate::workspace_removal_paths::{
    artifact_workspace, checked_directory, trash_destination, trash_identity_error as unsafe_path,
    trash_io_error as io_error, trash_root,
};
use crate::{fs_durability, paths};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OwnedPath {
    relative: PathBuf,
    // Retain the original spelling of destinations and publication journals.
    pub(super) name_device: u64,
    home_device: u64,
    inode: u64,
    workspace: Option<String>,
}

/// The admitted inventory is immutable. Every owned slot must produce its
/// exact process-zero receipt before the fenced publisher can expose absence.
pub(crate) struct PendingRemoval {
    request: RemoveWorkspacePayload,
    remaining: BTreeSet<AgentSlot>,
}

impl PendingRemoval {
    // formal: blocked — Project the Serde request and ordered BTreeSet entries into paired byte views. | removal_inventory_contract
    pub(crate) fn new(
        request: RemoveWorkspacePayload,
        remaining: BTreeSet<AgentSlot>,
    ) -> Result<Self> {
        // The set is unique and ordered. Keep the input multiplicity when ordering its borrowed slots.
        let mut requested: Vec<_> = request.agent_slots.iter().collect();
        requested.sort_unstable();
        let pairs: Vec<_> = requested
            .iter()
            .zip(&remaining)
            .map(|(input, slot)| (input.as_str().as_bytes(), slot.as_str().as_bytes()))
            .collect();
        if !removal_inventory(requested.len(), remaining.len(), &pairs) {
            return Err(finality_unconfirmed());
        }
        Ok(Self { request, remaining })
    }

    pub(crate) fn confirm(
        &mut self,
        expected: &AgentSlot,
        receipt: StopAgentReceipt,
    ) -> Result<()> {
        self.consume(
            expected,
            Some((
                receipt.rt_op_id.as_bytes(),
                receipt.slot.as_str().as_bytes(),
                receipt.live_processes,
            )),
        )
    }

    /// Called only after the durable ledger confirms exact slot-lineage absence.
    pub(crate) fn confirm_absent(&mut self, slot: &AgentSlot) -> Result<()> {
        self.consume(slot, None)
    }

    // formal: blocked — Observe and consume a slot in the private BTreeSet only after validating the supplied evidence. | stop_evidence_contract
    fn consume(&mut self, slot: &AgentSlot, stopped: Option<(&[u8], &[u8], u32)>) -> Result<()> {
        let expected = (self.request.rt_op_id.as_bytes(), slot.as_str().as_bytes());
        if !stop_evidence(expected, self.remaining.contains(slot), stopped) {
            return Err(finality_unconfirmed());
        }
        self.remaining.remove(slot);
        Ok(())
    }

    // formal: blocked — Observe the remaining BTreeSet length before the filesystem publication. | children_joined_contract
    pub(crate) fn publish(self, home: &Path) -> Result<RemoveWorkspaceReceipt> {
        if !children_joined(self.remaining.len()) {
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
    pub(crate) fn capture(home: &Path, path: &Path) -> Result<Self> {
        let relative = Self::relative(home, path)?;
        let metadata = checked_directory(home, &relative)?;
        let workspace = if relative.components().count() == 1 {
            artifact_workspace(path)?
        } else {
            None
        };
        Ok(Self {
            relative,
            name_device: metadata.dev(),
            home_device: metadata.dev(),
            inode: metadata.ino(),
            workspace,
        })
    }

    pub(crate) fn expected(home: &Path, path: &Path, (device, inode): (u64, u64)) -> Result<Self> {
        Ok(Self {
            relative: Self::relative(home, path)?,
            name_device: device,
            home_device: fs::symlink_metadata(home).map_err(io_error)?.dev(),
            inode,
            workspace: None,
        })
    }

    pub(crate) fn identity(&self) -> (u64, u64) {
        (self.name_device, self.inode)
    }

    fn relative(home: &Path, path: &Path) -> Result<PathBuf> {
        let relative = path.strip_prefix(home).map_err(|_| unsafe_path())?;
        let relative =
            paths::safe_relative(relative.to_str().ok_or_else(unsafe_path)?, "owned path")?;
        if relative.starts_with(".trash") {
            return Err(unsafe_path());
        }
        Ok(relative)
    }

    // formal: blocked — Read the Unix MetadataExt device number and inode from a native directory observation. | trash_identity_contract
    pub(super) fn matches(&self, metadata: &fs::Metadata) -> bool {
        trash_identity(
            (self.home_device, self.inode),
            metadata.is_dir(),
            (metadata.dev(), metadata.ino()),
        )
    }

    fn matches_workspace(&self, path: &Path, metadata: &fs::Metadata, id: &str) -> bool {
        self.matches(metadata)
            && super::checked_checkout(path, id).is_ok_and(|checked| self.matches(&checked))
    }
}

/// Publish removal after fencing child admissions and joining their processes.
pub(crate) fn remove_workspace(
    home: &Path,
    request: &RemoveWorkspacePayload,
) -> Result<RemoveWorkspaceReceipt> {
    paths::safe_component(&request.workspace_id, "workspace ID")?;
    paths::safe_component(&request.name, "workspace name")?;
    if !cma_runtime::enforcement::lower_hex(request.rt_op_id.as_bytes(), 64) {
        return Err(unsafe_path());
    }
    crate::workspace_removal_paths::isolate_removed_workspace(home, request)
        .map_err(|error| super::discard_unconfirmed(error.detail))?;
    Ok(RemoveWorkspaceReceipt {
        rt_op_id: request.rt_op_id.clone(),
        workspace_id: request.workspace_id.clone(),
    })
}

pub(crate) fn has_legacy_trash_entry(
    home: &Path,
    target: &OwnedPath,
    operation: &str,
    workspace_id: &str,
) -> Result<bool> {
    let root = trash_root(home)?;
    let path = trash_destination(
        &root,
        &target.relative,
        target.identity(),
        operation,
        None,
        false,
    )?;
    verified_entry(&path, target, workspace_id)
}

fn verified_entry(path: &Path, target: &OwnedPath, workspace_id: &str) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if target.matches_workspace(path, &metadata, workspace_id) => Ok(true),
        Ok(_) if path_missing(path)? => Ok(false),
        Ok(_) => Err(unsafe_path()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

fn path_missing(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(io_error(error)),
    }
}

/// Publish a reclaimable destination only after durable isolation.
pub(crate) fn release_held_trash(
    home: &Path,
    target: &OwnedPath,
    operation: &str,
    workspace_id: &str,
) -> Result<()> {
    let root = trash_root(home)?;
    let path = |identity, held| {
        trash_destination(
            &root,
            &target.relative,
            target.identity(),
            operation,
            identity,
            held,
        )
    };
    let ready = path(Some(workspace_id), false)?;
    for source in [path(None, true)?, path(None, false)?] {
        if verified_entry(&source, target, workspace_id)? {
            #[cfg(all(test, target_os = "linux"))]
            crate::supervisor::Supervisor::run_workspace_discard_hook(&source);
            if verified_entry(&source, target, workspace_id)? {
                return publish_ready(&source, &ready);
            }
        }
    }
    verify_published(&root, &ready, None, target, Some(workspace_id))
}

pub(crate) fn hold_in_trash(
    home: &Path,
    target: &OwnedPath,
    operation_id: &str,
    workspace_id: &str,
) -> Result<()> {
    let root = trash_root(home)?;
    let destination = trash_destination(
        &root,
        &target.relative,
        target.identity(),
        operation_id,
        None,
        true,
    )?;
    move_verified(home, target, &destination, operation_id, Some(workspace_id))
}

pub(crate) fn atomic_move_to_trash(
    home: &Path,
    target: &OwnedPath,
    operation_id: &str,
) -> Result<()> {
    let root = trash_root(home)?;
    let lock = shared_move_lock(&root)?;
    lock.lock().map_err(io_error)?;
    let pending = SharedMove {
        relative: target.relative.clone(),
        workspace: target.workspace.clone(),
        operation: operation_id.into(),
        identity: target.identity(),
    };
    let workspace = pending.workspace.as_deref();
    let legacy = trash_destination(
        &root,
        &target.relative,
        target.identity(),
        operation_id,
        None,
        false,
    )?;
    let ready = pending.ready(&root)?;
    if !path_missing(&ready)? || !path_missing(&reclaim_path(&ready)?)? || !path_missing(&legacy)? {
        return verify_published(&root, &ready, Some(&legacy), target, workspace);
    }
    let private = pending.private(&root)?;
    pending.persist(&root)?;
    move_verified(home, target, &private, operation_id, workspace)?;
    #[cfg(all(test, target_os = "linux"))]
    crate::supervisor::Supervisor::run_workspace_discard_hook(&private);
    pending.publish(home, &root)
}

fn publish_ready(source: &Path, ready: &Path) -> Result<()> {
    fs_durability::rename_noreplace(source, ready).map_err(io_error)
}

fn verify_published(
    root: &Path,
    ready: &Path,
    legacy: Option<&Path>,
    target: &OwnedPath,
    workspace: Option<&str>,
) -> Result<()> {
    let reclaiming = reclaim_path(ready)?;
    for path in [Some(ready), Some(reclaiming.as_path()), legacy]
        .into_iter()
        .flatten()
    {
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if target.matches(&metadata)
                    && ((path == reclaiming && has_reclaim_authorization(path)?)
                        || matches_owned(target, path, &metadata, workspace))
                {
                    break;
                }
                if !path_missing(path)? {
                    return Err(unsafe_path());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(io_error(error)),
        }
    }
    fs_durability::sync_directory(root).map_err(io_error)
}

fn matches_owned(
    target: &OwnedPath,
    path: &Path,
    metadata: &fs::Metadata,
    workspace_id: Option<&str>,
) -> bool {
    match workspace_id {
        Some(id) => target.matches_workspace(path, metadata, id),
        None => target.matches(metadata),
    }
}

fn move_verified(
    home: &Path,
    target: &OwnedPath,
    destination: &Path,
    operation_id: &str,
    workspace_id: Option<&str>,
) -> Result<()> {
    let source = home.join(&target.relative);
    let matches =
        |path: &Path, metadata: &fs::Metadata| matches_owned(target, path, metadata, workspace_id);
    match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            if !matches(destination, &metadata) {
                return Err(unsafe_path());
            }
            if fs::symlink_metadata(&source).is_ok_and(|metadata| target.matches(&metadata)) {
                return Err(unsafe_path());
            }
            fs_durability::sync_parent(&source).map_err(io_error)?;
            fs_durability::sync_parent(destination).map_err(io_error)?;
            tracing::debug!(
                event = "trash_transition",
                operation_id,
                device = target.home_device,
                inode = target.inode,
                outcome = "replay"
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let actual = checked_directory(home, &target.relative)?;
            if !matches(&source, &actual) {
                return Err(unsafe_path());
            }
            #[cfg(all(test, target_os = "linux"))]
            crate::supervisor::Supervisor::run_workspace_discard_hook(&source);
            let started = Instant::now();
            fs_durability::rename_noreplace_entry(&source, destination).map_err(io_error)?;
            let elapsed_ms = started.elapsed().as_millis();
            let synced = fs_durability::sync_renamed_entry(&source, destination);
            let isolated = fs::symlink_metadata(destination).map_err(io_error)?;
            if !matches(destination, &isolated) {
                synced.map_err(io_error)?;
                if target.matches(&isolated) {
                    fs_durability::rename_noreplace(destination, &source).map_err(io_error)?;
                }
                return Err(unsafe_path());
            }
            tracing::debug!(
                event = "trash_transition",
                operation_id,
                device = target.home_device,
                inode = target.inode,
                elapsed_ms,
                outcome = "isolated"
            );
            synced.map_err(io_error)?;
        }
        Err(error) => return Err(io_error(error)),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_consumes_exact_zero_process_receipts_once() {
        let a = AgentSlot::new("a");
        let b = AgentSlot::new("b");
        let payload = RemoveWorkspacePayload {
            rt_op_id: "a".repeat(64),
            workspace_id: "project".into(),
            name: "checkout".into(),
            agent_slots: vec![b.clone(), a.clone()],
        };
        let slots = BTreeSet::from([a.clone(), b.clone()]);
        let mut duplicate = payload.clone();
        duplicate.agent_slots.push(b.clone());
        assert!(PendingRemoval::new(duplicate, slots.clone()).is_err());
        assert!(PendingRemoval::new(payload.clone(), BTreeSet::from([a.clone()])).is_err());
        let mut removal = PendingRemoval::new(payload.clone(), slots.clone()).unwrap();
        let mut stopped = StopAgentReceipt {
            rt_op_id: "b".repeat(64),
            slot: b.clone(),
            live_processes: 0,
        };
        assert!(removal.confirm(&b, stopped.clone()).is_err());
        stopped.rt_op_id = payload.rt_op_id;
        stopped.live_processes = 1;
        assert!(removal.confirm(&b, stopped.clone()).is_err());
        assert_eq!(removal.remaining, slots);
        stopped.live_processes = 0;
        assert!(removal.confirm(&a, stopped.clone()).is_err());
        assert_eq!(removal.remaining, slots);
        removal.confirm(&b, stopped.clone()).unwrap();
        assert!(removal.confirm(&b, stopped).is_err());
        assert_eq!(removal.remaining, BTreeSet::from([a]));
        let error = removal.publish(Path::new("")).unwrap_err();
        assert_eq!(error.code, "workspace_child_finality_unconfirmed");
        assert!(error.retryable);
    }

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
        let moved = fs::read_dir(home.join(".trash"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(!live.exists());
        assert!(moved.exists());
        fs::create_dir(&live).unwrap();
        fs::create_dir_all(live.join(".git/info")).unwrap();
        fs::write(live.join(".git/info/cma-workspace-id"), "successor").unwrap();
        fs::write(live.join("new"), b"new").unwrap();
        assert_eq!(remove_workspace(&home, &request).unwrap(), receipt);
        release_held_trash(&home, &target, &op, "original").unwrap();
        assert!(moved.exists());
        assert_eq!(sweep_once(home.clone(), 1).await.unwrap(), 1);
        assert!(!moved.exists());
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
        fs::create_dir_all(live.join(".git/info")).unwrap();
        fs::write(live.join(".git/info/cma-workspace-id"), "original").unwrap();
        fs::write(live.join("original"), b"preserved").unwrap();
        let original = OwnedPath::capture(&home, &live).unwrap();
        let mut target = original.clone();
        target.inode = target.inode.wrapping_add(1);
        assert!(hold_in_trash(&home, &target, "operation", "original").is_err());
        target = original;
        target.home_device = target.home_device.wrapping_add(1);
        assert!(hold_in_trash(&home, &target, "operation", "original").is_err());
        std::os::unix::fs::symlink(&live, home.join("alias")).unwrap();
        assert!(OwnedPath::capture(&home, &home.join("alias")).is_err());
        assert!(live.is_dir());
        assert_eq!(fs::read(live.join("original")).unwrap(), b"preserved");
        fs::remove_dir_all(home).unwrap();
    }
}
