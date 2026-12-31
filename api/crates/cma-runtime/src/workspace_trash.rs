//! Isolate owned directories before reclaiming them outside the mutation reply.
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cma_runtime::workspace_removal_pending_rules::{
    pending_removal_confirm, pending_removal_inventory, pending_removal_publish, pending_removal_receipt,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{
    RemoveWorkspacePayload, RemoveWorkspaceReceipt, StopAgentReceipt,
};

use cma_runtime::enforcement::lower_hex;
use cma_runtime::filesystem_rules::{
    workspace_trash_identity_probe, workspace_trash_move,
    workspace_trash_after_rename, workspace_trash_authorization, workspace_trash_owned,
    workspace_trash_relative, workspace_trash_release_order, workspace_trash_replay_order,
    WorkspaceTrashAfterRename,
};
use crate::agent_home::{home_entry_kind, home_io_kind};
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
    // formal: core — Require the entire admitted Agent set in the request, with no duplicate slots. | workspace_removal_pending_rules::pending_removal_inventory
    pub(crate) fn new(
        request: RemoveWorkspacePayload,
        remaining: BTreeSet<AgentSlot>,
    ) -> Result<Self> {
        let requested = request.agent_slots.iter().cloned().collect::<BTreeSet<_>>();
        let listed: Vec<_> = requested.iter().map(|slot| slot.as_str().as_bytes()).collect();
        let admitted: Vec<_> = remaining.iter().map(|slot| slot.as_str().as_bytes()).collect();
        if !pending_removal_inventory(request.agent_slots.len(), &listed, &admitted) {
            return Err(finality_unconfirmed());
        }
        Ok(Self { request, remaining })
    }

    // formal: core — Confirm the receipt's own slot only at the exact admitted operation and zero live processes. | workspace_removal_pending_rules::pending_removal_receipt
    pub(crate) fn confirm(&mut self, receipt: StopAgentReceipt) -> Result<()> {
        let slot = pending_removal_receipt(
            receipt.rt_op_id.as_bytes(),
            self.request.rt_op_id.as_bytes(),
            receipt.live_processes,
            receipt.slot,
        )
        .map_err(|()| finality_unconfirmed())?;
        self.confirm_absent(&slot)
    }

    /// Called only after the durable ledger confirms exact slot-lineage absence.
    // formal: core — Accept only a confirmation that removes a remaining admitted slot. | workspace_removal_pending_rules::pending_removal_confirm
    pub(crate) fn confirm_absent(&mut self, slot: &AgentSlot) -> Result<()> {
        pending_removal_confirm(self.remaining.take(slot))
            .map(|_| ())
            .map_err(|()| finality_unconfirmed())
    }

    // formal: core — Hand the original fenced request to the remover only when all slots have confirmed. | workspace_removal_pending_rules::pending_removal_publish
    pub(crate) fn publish(self, home: &Path) -> Result<RemoveWorkspaceReceipt> {
        let request = pending_removal_publish(self.remaining.len(), self.request)
            .map_err(|()| finality_unconfirmed())?;
        remove_workspace(home, &request)
    }
}

// formal: no decision — Return the fixed refusal for unconfirmed workspace child finality.
fn finality_unconfirmed() -> RuntimeError {
    RuntimeError::unavailable(
        "workspace_child_finality_unconfirmed",
        "workspace removal requires all owned child processes to be joined",
    )
}

#[cfg(test)]
mod pending_removal_tests {
    use super::*;

    #[test]
    fn removal_preserves_the_remaining_slots_on_a_refused_confirmation() {
        let slot = AgentSlot::new("slot-a");
        let foreign_slot = AgentSlot::new("slot-b");
        let request = RemoveWorkspacePayload {
            rt_op_id: "remove".into(),
            workspace_id: "workspace".into(),
            name: "project".into(),
            agent_slots: vec![slot.clone()],
        };
        let inventory = BTreeSet::from([slot.clone()]);
        let mut duplicate = request.clone();
        duplicate.agent_slots.push(slot.clone());
        assert!(PendingRemoval::new(duplicate, inventory.clone()).is_err());

        let early = PendingRemoval::new(request.clone(), inventory.clone()).unwrap();
        assert_eq!(
            early.publish(Path::new("missing-home")).unwrap_err().code,
            "workspace_child_finality_unconfirmed",
        );
        let mut pending = PendingRemoval::new(request, inventory.clone()).unwrap();
        for (operation, live_processes, receipt_slot) in [
            ("other", 0, slot.clone()),
            ("remove", 1, slot.clone()),
            ("remove", 0, foreign_slot),
        ] {
            let refusal = pending.confirm(StopAgentReceipt {
                rt_op_id: operation.into(),
                slot: receipt_slot,
                live_processes,
            }).unwrap_err();
            assert_eq!(refusal.code, "workspace_child_finality_unconfirmed");
            assert_eq!(pending.remaining, inventory);
        }
        pending.confirm(StopAgentReceipt {
            rt_op_id: "remove".into(),
            slot: slot.clone(),
            live_processes: 0,
        }).unwrap();
        assert!(pending.remaining.is_empty());
        assert!(pending.confirm_absent(&slot).is_err());
    }
}

impl OwnedPath {
    // formal: core — Check the direct-child identity probe before reading its marker. | filesystem_rules::workspace_trash_identity_probe
    pub(crate) fn capture(home: &Path, path: &Path) -> Result<Self> {
        let relative = Self::relative(home, path)?;
        let metadata = checked_directory(home, &relative)?;
        let workspace = if workspace_trash_identity_probe(relative.components().count()) {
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

    // formal: core — Apply the checked relative scope before retaining the original name device and inode. | filesystem_rules::workspace_trash_relative
    pub(crate) fn expected(home: &Path, path: &Path, (device, inode): (u64, u64)) -> Result<Self> {
        Ok(Self {
            relative: Self::relative(home, path)?,
            name_device: device,
            home_device: fs::symlink_metadata(home).map_err(io_error)?.dev(),
            inode,
            workspace: None,
        })
    }

    // formal: no decision — Carry the retained name device and inode.
    pub(crate) fn identity(&self) -> (u64, u64) {
        (self.name_device, self.inode)
    }

    // formal: core — Refuse the trash root after normalizing the observed path. | filesystem_rules::workspace_trash_relative
    fn relative(home: &Path, path: &Path) -> Result<PathBuf> {
        let relative = path.strip_prefix(home).map_err(|_| unsafe_path())?;
        let relative =
            paths::safe_relative(relative.to_str().ok_or_else(unsafe_path)?, "owned path")?;
        if !workspace_trash_relative(&paths::path_parts(&relative)) {
            return Err(unsafe_path());
        }
        Ok(relative)
    }

    // formal: core — Require the same device and inode on an actual directory. | filesystem_rules::workspace_trash_owned
    pub(super) fn matches(&self, metadata: &fs::Metadata) -> bool {
        workspace_trash_owned(
            home_entry_kind(metadata), self.home_device, self.inode, metadata.dev(), metadata.ino(),
        )
    }

    // formal: core — Check the original identity before and after the Workspace reader. | filesystem_rules::workspace_trash_owned
    fn matches_workspace(&self, path: &Path, metadata: &fs::Metadata, id: &str) -> bool {
        self.matches(metadata)
            && super::checked_checkout(path, id).is_ok_and(|checked| self.matches(&checked))
    }
}

/// Publish removal after fencing child admissions and joining their processes.
// formal: core — Apply the original operation byte contract before isolation. | enforcement::lower_hex
pub(crate) fn remove_workspace(
    home: &Path,
    request: &RemoveWorkspacePayload,
) -> Result<RemoveWorkspaceReceipt> {
    paths::safe_component(&request.workspace_id, "workspace ID")?;
    paths::safe_component(&request.name, "workspace name")?;
    if !lower_hex(request.rt_op_id.as_bytes(), 64) {
        return Err(unsafe_path());
    }
    crate::workspace_removal_paths::isolate_removed_workspace(home, request)
        .map_err(|error| super::discard_unconfirmed(error.detail))?;
    Ok(RemoveWorkspaceReceipt {
        rt_op_id: request.rt_op_id.clone(),
        workspace_id: request.workspace_id.clone(),
    })
}

// formal: core — Probe the exact legacy name for the still-owned Workspace. | filesystem_rules::workspace_removal_prefix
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

// formal: core — Read the native observation through the checked missing classification before identity verification. | filesystem_rules::workspace_trash_move
fn verified_entry(path: &Path, target: &OwnedPath, workspace_id: &str) -> Result<bool> {
    let observed = fs::symlink_metadata(path).map_err(|error| (home_io_kind(&error), error));
    match workspace_trash_move(observed).map_err(io_error)? {
        Some(metadata) if target.matches_workspace(path, &metadata, workspace_id) => Ok(true),
        Some(_) if path_missing(path)? => Ok(false),
        Some(_) => Err(unsafe_path()),
        None => Ok(false),
    }
}

// formal: core — Use the missing observation only, and retain other failures. | filesystem_rules::workspace_trash_move
fn path_missing(path: &Path) -> Result<bool> {
    let observed = fs::symlink_metadata(path).map(|_| ()).map_err(|error| (home_io_kind(&error), error));
    workspace_trash_move(observed).map(|present| present.is_none()).map_err(io_error)
}

/// Publish a reclaimable destination only after durable isolation.
// formal: core — Verify held before legacy, rechecking custody before publication. | filesystem_rules::workspace_trash_release_order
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
    for source in workspace_trash_release_order(path(None, true)?, path(None, false)?) {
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

// formal: core — Use the held name for the exact recorded identity. | filesystem_rules::workspace_removal_prefix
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

// formal: core — Use checked native observations to choose replay before persisting and moving a fresh entry. | filesystem_rules::workspace_trash_move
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

// formal: core — Publish with the checked parent synchronization after the no-replace rename. | fs_durability_rules::durability_distinct_parents
fn publish_ready(source: &Path, ready: &Path) -> Result<()> {
    fs_durability::rename_noreplace(source, ready).map_err(io_error)
}

// formal: core — Check ready, reclaiming and legacy in order, accepting authorization only at the matching reclaim path. | filesystem_rules::workspace_trash_replay_order
fn verify_published(
    root: &Path,
    ready: &Path,
    legacy: Option<&Path>,
    target: &OwnedPath,
    workspace: Option<&str>,
) -> Result<()> {
    let reclaiming = reclaim_path(ready)?;
    for path in workspace_trash_replay_order(ready, reclaiming.as_path(), legacy).into_iter().flatten() {
        let observed = fs::symlink_metadata(path).map_err(|error| (home_io_kind(&error), error));
        match workspace_trash_move(observed).map_err(io_error)? {
            Some(metadata) => {
                if target.matches(&metadata) {
                    let may_read_authorization = workspace_trash_authorization(
                        home_entry_kind(&metadata), target.home_device, target.inode,
                        metadata.dev(), metadata.ino(), &paths::path_parts(path),
                        &paths::path_parts(&reclaiming),
                    );
                    if (may_read_authorization && has_reclaim_authorization(path)?)
                        || matches_owned(target, path, &metadata, workspace)
                    {
                        break;
                    }
                }
                if !path_missing(path)? {
                    return Err(unsafe_path());
                }
            }
            None => {}
        }
    }
    fs_durability::sync_directory(root).map_err(io_error)
}

// formal: core — Check the observed ownership with the optional retained Workspace identity. | filesystem_rules::workspace_trash_owned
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

// formal: core — Keep destination replay separate from fresh rename and restore only the still-owned inode. | filesystem_rules::workspace_trash_after_rename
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
    let observed = fs::symlink_metadata(destination).map_err(|error| (home_io_kind(&error), error));
    match workspace_trash_move(observed).map_err(io_error)? {
        Some(metadata) => {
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
        None => {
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
            let checkout = if target.matches(&isolated) {
                workspace_id.and_then(|id| super::checked_checkout(destination, id).ok())
            } else {
                None
            };
            let verified = checkout.as_ref().map(|metadata| {
                (home_entry_kind(metadata), metadata.dev(), metadata.ino())
            });
            match workspace_trash_after_rename(
                home_entry_kind(&isolated), target.home_device, target.inode,
                isolated.dev(), isolated.ino(), workspace_id, verified,
            ) {
                WorkspaceTrashAfterRename::Preserve => {}
                WorkspaceTrashAfterRename::Refuse => {
                    synced.map_err(io_error)?;
                    return Err(unsafe_path());
                }
                WorkspaceTrashAfterRename::Restore => {
                    synced.map_err(io_error)?;
                    fs_durability::rename_noreplace(destination, &source).map_err(io_error)?;
                    return Err(unsafe_path());
                }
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
