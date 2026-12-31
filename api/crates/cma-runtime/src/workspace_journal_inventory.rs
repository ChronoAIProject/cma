//! Validate offline journal entries and corroborate ownership of retired trash.
use crate::fs_durability;
use crate::workspace_removal_intent::{read_cleanup, save_cleanup};
use crate::workspace_removal_paths::{
    qualified_trash_operation, trash_identity_error as unsafe_path, trash_io_error as io_error,
    trash_root, validate_tree,
};
use cma_runtime::workspace_trash_rules::{
    historical_parent_observed, reclaim_permit, reclaim_preparation, saved_trash_name_matches,
    trash_authority, trash_digest_valid, trash_last_separator, trash_log_operation,
    trash_cleanup_component, trash_reclaim_effects, TrashReclaimEffect,
    trash_directory_identity, trash_entry, trash_entry_name_offset, trash_historical_source,
    trash_isolation_target, trash_mount_identity, trash_permit_cleanup, trash_permit_inspection,
    trash_permit_path_matches, workspace_trash_inventory_owner, IsolatedPathObservation,
    ReclaimPreparation, TrashAuthority, TrashEntry, TrashHistoricalSource, TrashInventoryLocation,
    TrashIsolationTarget, TrashPermitCleanup, TrashPermitInspection, AUTHORIZATION_PREFIX,
    RECLAIM_PREFIX, trash_sweep_count, trash_sweep_has_budget, trash_sweeper_stops,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::validation::LegacyTrash;
use super::{corrupt, io, validate_stored, Record};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use cma_runtime::workspace_journal_rules::workspace_journal_bytes;

// formal: core — Decode a bounded record only for the checked Sandbox and canonical path. | workspace_trash_rules::workspace_trash_inventory_owner
pub(crate) fn validate_inventory(
    bytes: &[u8],
    config: &RuntimeConfig,
    path: &Path,
    temporary: bool,
) -> Result<()> {
    if !workspace_journal_bytes(bytes.len() as u64) {
        return Err(corrupt("workspace operation journal entry is oversized"));
    }
    let record: Record = serde_json::from_slice(bytes)
        .map_err(|_| corrupt("workspace operation journal payload is invalid"))?;
    let expected_path;
    let observed_parts;
    let expected_parts;
    let location = if temporary {
        TrashInventoryLocation::Temporary
    } else {
        expected_path = io::journal_path(&config.state_root, &record.operation_id);
        observed_parts = crate::paths::path_parts(path);
        expected_parts = crate::paths::path_parts(&expected_path);
        TrashInventoryLocation::Canonical {
            observed: &observed_parts,
            expected: &expected_parts,
        }
    };
    if !workspace_trash_inventory_owner(
        location,
        record.sandbox_id.as_bytes(),
        config.sandbox_id.as_bytes(),
    ) {
        return Err(corrupt("workspace operation journal identity is invalid"));
    }
    validate_stored(&record, &config.home, config.allow_local_git)
}

// formal: core — Name the isolated cleanup entry using the checked decoded component. | workspace_trash_rules::trash_cleanup_component
pub(crate) fn reclaim_path(path: &Path) -> Result<PathBuf> {
    let name = trash_cleanup_component(path.file_name().and_then(|name| name.to_str()))
        .map_err(|()| unsafe_path())?;
    Ok(path.with_file_name(format!("{RECLAIM_PREFIX}{name}")))
}

// formal: core — Derive the permit from exactly the checked decoded component. | workspace_trash_rules::trash_cleanup_component
fn authorization_path(path: &Path) -> Result<PathBuf> {
    let name = trash_cleanup_component(path.file_name().and_then(|name| name.to_str()))
        .map_err(|()| unsafe_path())?;
    Ok(authorization_path_for_name(path, name))
}

// formal: no decision — Format the supplied name digest in the permit path.
fn authorization_path_for_name(path: &Path, name: &str) -> PathBuf {
    path.with_file_name(format!(
        "{AUTHORIZATION_PREFIX}{:x}",
        Sha256::digest(name.as_bytes())
    ))
}

// formal: core — Read the saved permit and compare it to the checked isolated name. | workspace_trash_rules::saved_trash_name_matches
pub(crate) fn has_reclaim_authorization(path: &Path) -> Result<bool> {
    let name = trash_cleanup_component(path.file_name().and_then(|name| name.to_str()))
        .map_err(|()| unsafe_path())?;
    let saved = read_cleanup::<String>(&authorization_path_for_name(path, name))?;
    Ok(saved_trash_name_matches(
        saved.as_deref().map(str::as_bytes),
        name.as_bytes(),
    ))
}

// formal: core — Authorize, recheck and remove the observed isolated entry and its permit in checked order. | workspace_trash_rules::trash_reclaim_effects
fn reclaim_entry(
    home: &Path,
    root: &Path,
    legacy: Option<&LegacyTrash>,
    entry: &fs::DirEntry,
) -> Result<bool> {
    let name = entry.file_name();
    let name = name.to_str().ok_or_else(unsafe_path)?;
    let entry_kind = trash_entry(name.as_bytes(), legacy.is_some());
    match entry_kind {
        TrashEntry::RecoverSharedMove => {
            super::recover_shared_move(home, root, &entry.path())?;
            return Ok(false);
        }
        TrashEntry::InspectPermit => {
            clean_sweep_authorization(root, &entry.path())?;
            return Ok(false);
        }
        TrashEntry::Hold => return Ok(false),
        TrashEntry::Ready | TrashEntry::Historical | TrashEntry::Isolated => {}
    }
    let ready_name = &name[trash_entry_name_offset(entry_kind).ok_or_else(unsafe_path)?..];
    let (prefix, inode) = trash_suffix(ready_name);
    let inode = u64::from_str_radix(inode, 16).map_err(|_| unsafe_path())?;
    let (prefix, name_device) = trash_suffix(prefix.ok_or_else(unsafe_path)?);
    let name_device = u64::from_str_radix(name_device, 16).map_err(|_| unsafe_path())?;
    let device = fs::symlink_metadata(home).map_err(io_error)?.dev();
    let (operation, digest) = trash_suffix(prefix.ok_or_else(unsafe_path)?);
    let operation = operation.ok_or_else(unsafe_path)?;
    if !trash_digest_valid(digest.as_bytes()) {
        return Err(unsafe_path());
    }
    let path = entry.path();
    let mount = fs_durability::mount_identity(root).map_err(io_error)?;
    require_isolated_identity(&path, (device, inode), mount)?;
    if entry_kind == TrashEntry::Historical {
        let parent = legacy.ok_or_else(unsafe_path)?.source_parent(
            &path,
            operation,
            digest,
            (name_device, inode),
        )?;
        match trash_historical_source(parent) {
            TrashHistoricalSource::Keep => return Ok(false),
            TrashHistoricalSource::SyncParent(parent) => {
                let ancestor = io::existing_trash_source_ancestor(home, &parent)?;
                fs_durability::sync_directory(&ancestor).map_err(io_error)?;
            }
        }
    }
    let isolated = match trash_isolation_target(entry_kind) {
        TrashIsolationTarget::Existing => path.clone(),
        TrashIsolationTarget::Derived => reclaim_path(&root.join(ready_name))?,
        TrashIsolationTarget::Refuse => return Err(unsafe_path()),
    };
    let permit = authorization_path(&isolated)?;
    let isolated_name = isolated
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unsafe_path)?;
    let saved = read_cleanup::<String>(&permit)?;
    let permit_action = reclaim_permit(
        entry_kind,
        saved.as_deref().map(str::as_bytes),
        isolated_name.as_bytes(),
    );
    for step in reclaim_preparation(permit_action).map_err(|()| unsafe_path())? {
        match step {
            ReclaimPreparation::Skip => {}
            ReclaimPreparation::AuthorizeOriginal => {
                authorize_trash_entry(legacy, &path, operation, digest, (name_device, inode))?;
            }
            ReclaimPreparation::IsolateAndAuthorize => {
                fs_durability::rename_noreplace(&path, &isolated).map_err(io_error)?;
                require_isolated_identity(&isolated, (device, inode), mount)?;
                authorize_trash_entry(legacy, &isolated, operation, digest, (name_device, inode))?;
            }
            ReclaimPreparation::SavePermit => save_cleanup(&permit, &isolated_name)?,
        }
    }

    for effect in trash_reclaim_effects(root, isolated.as_path(), permit.as_path(), (device, inode), mount) {
        match effect {
            TrashReclaimEffect::SyncPermitParent(root) => {
                // Repair a parent-sync failure after the permit was published.
                fs_durability::sync_directory(root).map_err(io_error)?;
            }
            TrashReclaimEffect::ValidateTree(path, device, mount) => {
                validate_tree(path, device, mount)?;
                #[cfg(all(test, target_os = "linux"))]
                crate::supervisor::Supervisor::run_workspace_discard_hook(path);
            }
            TrashReclaimEffect::RecheckEntry(path, device, inode, mount) => {
                require_isolated_identity(path, (device, inode), mount)?;
            }
            TrashReclaimEffect::RemoveTree(path) => fs_durability::remove_dir_all(path).map_err(io_error)?,
            TrashReclaimEffect::RemovePermit(path) => fs_durability::remove_file(path).map_err(io_error)?,
        }
    }
    tracing::debug!(
        event = "trash_transition",
        operation_id = normalized_trash_operation(operation),
        device,
        inode,
        outcome = "reclaimed",
        "isolated directory reclaimed"
    );
    Ok(true)
}

// formal: core — Borrow the suffix and preceding filename at the checked separator. | workspace_trash_rules::trash_last_separator
fn trash_suffix(name: &str) -> (Option<&str>, &str) {
    match trash_last_separator(name.as_bytes()) {
        Some(at) => (Some(&name[..at]), &name[at + 1..]),
        None => (None, name),
    }
}

// formal: core — Borrow the original logged operation at its checked boundary. | workspace_trash_rules::trash_log_operation
fn normalized_trash_operation(name: &str) -> &str {
    &name[trash_log_operation(name.as_bytes())..]
}

// formal: core — Read the receipts using the checked authorization order. | workspace_trash_rules::trash_authority
fn authorize_trash_entry(
    legacy: Option<&LegacyTrash>,
    path: &Path,
    operation: &str,
    digest: &str,
    identity: (u64, u64),
) -> Result<()> {
    let qualified = qualified_trash_operation(operation, path)?.is_some();
    let legacy = match trash_authority(qualified, legacy.is_some()) {
        TrashAuthority::Qualified => return Ok(()),
        TrashAuthority::Refuse => return Err(unsafe_path()),
        TrashAuthority::ObserveHistorical => legacy.expect("historical trash authority exists"),
    };
    let historical_parent = legacy.source_parent(path, operation, digest, identity)?;
    if !historical_parent_observed(historical_parent) {
        return Err(unsafe_path());
    }
    Ok(())
}

// formal: core — Read the permit and remove it only after the checked isolated entry is absent. | workspace_trash_rules::trash_permit_cleanup
fn clean_sweep_authorization(root: &Path, permit: &Path) -> Result<()> {
    clean_sweep_authorization_with_probe(root, permit, |path| fs::symlink_metadata(path))
}

// formal: core — Retain every native probe failure and apply the checked permit action only on a successful observation. | workspace_trash_rules::trash_permit_cleanup
fn clean_sweep_authorization_with_probe(
    root: &Path,
    permit: &Path,
    observe_isolated: impl FnOnce(&Path) -> std::io::Result<fs::Metadata>,
) -> Result<()> {
    let saved = read_cleanup::<String>(permit)?;
    let isolated = match trash_permit_inspection(saved.as_deref()) {
        TrashPermitInspection::Keep => return Ok(()),
        TrashPermitInspection::Refuse => return Err(unsafe_path()),
        TrashPermitInspection::Inspect(name) => root.join(name),
    };
    let expected = authorization_path(&isolated)?;
    if !trash_permit_path_matches(
        &crate::paths::path_parts(permit),
        &crate::paths::path_parts(&expected),
    ) {
        return Err(unsafe_path());
    }
    let observed = match io::observe_journal_entry(observe_isolated(&isolated)).map_err(io_error)? {
        Some(_) => IsolatedPathObservation::Present,
        None => IsolatedPathObservation::Absent,
    };
    match trash_permit_cleanup(observed) {
        TrashPermitCleanup::Retain => Ok(()),
        TrashPermitCleanup::Remove => fs_durability::remove_file(permit).map_err(io_error),
    }
}

// formal: core — Read filesystem directory and mount metadata in the checked identity order. | workspace_trash_rules::trash_directory_identity
fn require_isolated_identity(path: &Path, identity: (u64, u64), mount: u64) -> Result<()> {
    let current = fs::symlink_metadata(path).map_err(io_error)?;
    if !trash_directory_identity(current.is_dir(), (current.dev(), current.ino()), identity)
        || !trash_mount_identity(
            fs_durability::mount_identity(path).map_err(io_error)?,
            mount,
        )
    {
        return Err(unsafe_path());
    }
    Ok(())
}

/// Keep the cursor between bounded passes so later entries can be reclaimed.
#[derive(Default)]
pub(crate) struct SweepCursor {
    entries: Option<fs::ReadDir>,
}

impl SweepCursor {
    #[cfg(test)]
    pub(crate) fn sweep(&mut self, home: &Path, maximum: usize) -> Result<usize> {
        self.sweep_with_legacy(home, None, maximum)
    }

    // formal: core — Retain the filesystem cursor and apply the checked pass budget and reclaim count. | workspace_trash_rules::trash_sweep_count
    pub(crate) fn sweep_with_legacy(
        &mut self,
        home: &Path,
        legacy: Option<&LegacyTrash>,
        maximum: usize,
    ) -> Result<usize> {
        let root = trash_root(home)?;
        if self.entries.is_none() {
            self.entries = Some(fs::read_dir(&root).map_err(io_error)?);
        }
        let mut reclaimed = 0;
        let mut inspected = 0;
        while trash_sweep_has_budget(inspected, maximum) {
            let Some(entry) = self.entries.as_mut().expect("cursor initialized").next() else {
                self.entries = None;
                break;
            };
            match entry
                .map_err(io_error)
                .and_then(|entry| reclaim_entry(home, &root, legacy, &entry))
            {
                Ok(removed) => reclaimed = trash_sweep_count(reclaimed, inspected, removed),
                Err(error) => tracing::warn!(code = error.code, "isolated trash entry refused"),
            }
            inspected += 1;
        }
        Ok(reclaimed)
    }
}

/// Each pass joins the blocking work before scheduling another.
// formal: core — Drive bounded blocking passes until the checked shutdown observation or a join failure. | workspace_trash_rules::trash_sweeper_stops
pub(crate) async fn run_sweeper(
    home: PathBuf,
    legacy: Option<std::sync::Arc<LegacyTrash>>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    const BATCH_SIZE: usize = 8;
    let mut cursor = SweepCursor::default();
    loop {
        if trash_sweeper_stops(Ok::<(), ()>(()), *shutdown.borrow()) {
            break;
        }
        let path = home.clone();
        let legacy = legacy.clone();
        match tokio::task::spawn_blocking(move || {
            let result = cursor.sweep_with_legacy(&path, legacy.as_deref(), BATCH_SIZE);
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
                // A closed watch does not need another read of the signal.
                let requested = result.is_ok() && *shutdown.borrow();
                if trash_sweeper_stops(result, requested) { break; }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_source::trash::OwnedPath;

    #[test]
    fn permit_cleanup_retains_failures_and_removes_only_after_observed_absence() {
        let root = std::env::temp_dir().join(format!("permit-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let name = "~reclaim-fixture";
        let isolated = root.join(name);
        let permit = authorization_path(&isolated).unwrap();
        save_cleanup(&permit, &name).unwrap();
        let before = fs::read(&permit).unwrap();
        let refusal = clean_sweep_authorization_with_probe(&root, &permit, |path| {
            assert_eq!(path, isolated);
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "probe denied"))
        }).unwrap_err();
        assert_eq!(refusal.code, "workspace_trash_unavailable");
        assert_eq!(refusal.detail, "probe denied");
        assert_eq!(fs::read(&permit).unwrap(), before);

        fs::create_dir(&isolated).unwrap();
        clean_sweep_authorization(&root, &permit).unwrap();
        assert_eq!(fs::read(&permit).unwrap(), before);
        fs::remove_dir(&isolated).unwrap();
        clean_sweep_authorization(&root, &permit).unwrap();
        assert_eq!(fs::symlink_metadata(&permit).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retained_directory_identity_resumes_legacy_shared_trash_move() {
        use crate::workspace_journal::{recover_shared_move, SharedMove};
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let source = home.join("checkout");
        let trash = home.join(".trash");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir(&trash).unwrap();
        fs::write(source.join("original"), "owned").unwrap();
        let metadata = fs::metadata(&source).unwrap();
        let movement = SharedMove {
            relative: "checkout".into(),
            workspace: None,
            operation: "fixture".into(),
            identity: (metadata.dev() ^ 1, metadata.ino()),
        };
        movement.persist(&trash).unwrap();
        let intent = fs::read_dir(&trash)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::rename(&source, movement.private(&trash).unwrap()).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("replacement"), "keep").unwrap();
        recover_shared_move(&home, &trash, &intent).unwrap();
        assert_eq!(
            fs::read(movement.ready(&trash).unwrap().join("original")).unwrap(),
            b"owned"
        );
        assert!(!intent.exists());
        assert_eq!(fs::read(source.join("replacement")).unwrap(), b"keep");
        assert_eq!(SweepCursor::default().sweep(&home, 1).unwrap(), 1);
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 0);
        fs::remove_dir_all(home).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn trash_resumed_reclamation_emits_original_operation_id() {
        use crate::supervisor::Supervisor;
        use crate::workspace_journal::SharedMove;
        use crate::workspace_source::trash::atomic_move_to_trash;

        for (relative, workspace) in [
            ("workspace", Some("original")),
            (".cma/agents/slot/home", None),
        ] {
            let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            let live = home.join(relative);
            fs::create_dir_all(&live).unwrap();
            if let Some(workspace) = workspace {
                fs::create_dir_all(live.join(".git/info")).unwrap();
                fs::write(live.join(".git/info/cma-workspace-id"), workspace).unwrap();
            }
            let operation = "trace-fixture";
            let target = OwnedPath::capture(&home, &live).unwrap();
            atomic_move_to_trash(&home, &target, operation).unwrap();
            let pending = SharedMove {
                relative: relative.into(),
                workspace: workspace.map(str::to_owned),
                operation: operation.into(),
                identity: target.identity(),
            };
            let isolated = reclaim_path(&pending.ready(&home.join(".trash")).unwrap()).unwrap();
            let interrupted = isolated.clone();
            Supervisor::set_workspace_discard_hook(&isolated, move || {
                if workspace.is_some() {
                    fs::remove_dir_all(interrupted.join(".git")).unwrap();
                }
                fs_durability::fail_remove_tree_for_test(&interrupted);
            });
            assert_eq!(SweepCursor::default().sweep(&home, 1).unwrap(), 0);
            assert!(isolated.is_dir());
            let log = home.join("sweep-events");
            let output = log.clone();
            let subscriber = tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_max_level(tracing::Level::DEBUG)
                .with_writer(move || {
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&output)
                        .unwrap()
                })
                .finish();
            tracing::subscriber::with_default(subscriber, || {
                assert_eq!(SweepCursor::default().sweep(&home, 8).unwrap(), 1);
            });
            let events = fs::read_to_string(log).unwrap();
            let event = events
                .lines()
                .find(|line| line.contains("reclaimed"))
                .unwrap();
            assert!(
                event.contains(&format!("operation_id=\"{operation}\"")),
                "{event}"
            );
            assert!(
                event.contains(&format!("device={}", pending.identity.0)),
                "{event}"
            );
            assert!(
                event.contains(&format!("inode={}", pending.identity.1)),
                "{event}"
            );
            fs::remove_dir_all(home).unwrap();
        }
    }

    #[test]
    fn trash_recovers_settled_historical_workspace_sources() {
        use crate::workspace_journal::{begin, Begin, LegacyTrash};
        use crate::workspace_removal_paths::trash_destination;
        use cma_runtime_wire::workspace::{WorkspaceRemoveReceipt, WorkspaceRemoveRequest};

        let fixture = crate::workspace_source::tests::RecoveryFixture::unstarted();
        let config = &fixture.config;
        crate::persistent_home::initialize(config).unwrap();
        let root = config.home.join(".trash");
        fs::create_dir(&root).unwrap();
        let request =
            WorkspaceRemoveRequest::new("workspace:retired:remove:v1", "retired", "workspace");
        let Begin::New(ticket) = begin::<WorkspaceRemoveReceipt, _>(
            &config.state_root,
            &config.home,
            config.allow_local_git,
            &config.sandbox_id,
            &request.workspace_id,
            "remove",
            &request.operation_id,
            &request.request_sha256,
            &request,
        )
        .unwrap() else {
            panic!("expected historical remove admission");
        };
        ticket
            .complete(&WorkspaceRemoveReceipt {
                operation_id: request.operation_id,
                request_sha256: request.request_sha256,
                workspace_id: request.workspace_id,
            })
            .unwrap();
        let unrelated = io::journal_path(&config.state_root, "workspace:unrelated:remove:v1");
        fs::write(unrelated, b"unreadable unrelated record").unwrap();
        let mut refused = Vec::new();
        for (source, lineage, eligible, held) in [
            ("workspace", "retired", true, false),
            (".cma/preparing/retired", "retired", true, false),
            (".cma/removing/retired", "retired", true, false),
            ("foreign-source", "retired", false, false),
            ("workspace", "successor", false, false),
            ("workspace", "retired", true, true),
            ("foreign-held", "retired", false, true),
        ] {
            let live = config.home.join(source);
            fs::create_dir_all(live.join(".git/info")).unwrap();
            fs::write(live.join(".git/info/cma-workspace-id"), lineage).unwrap();
            let target = OwnedPath::capture(&config.home, &live).unwrap();
            let trash = trash_destination(
                &root,
                Path::new(source),
                target.identity(),
                "retired",
                None,
                held,
            )
            .unwrap();
            fs::rename(live, &trash).unwrap();
            if !eligible {
                refused.push(trash);
            }
        }
        let legacy = LegacyTrash {
            config: config.clone(),
            read_indexed: None,
        };
        let mut next = config.clone();
        next.generation += 1;
        crate::persistent_home::initialize(&next).unwrap();
        assert_eq!(
            SweepCursor::default()
                .sweep_with_legacy(&config.home, Some(&legacy), 16)
                .unwrap(),
            0
        );
        let current = LegacyTrash {
            config: next,
            read_indexed: None,
        };
        assert_eq!(
            SweepCursor::default()
                .sweep_with_legacy(&config.home, Some(&current), 16)
                .unwrap(),
            4
        );
        assert!(refused.iter().all(|path| path.is_dir()));
    }
}
