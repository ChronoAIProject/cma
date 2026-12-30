//! Validate offline journal entries and corroborate ownership of retired trash.
use crate::fs_durability;
use crate::workspace_removal_intent::{read_cleanup, save_cleanup};
use crate::workspace_removal_paths::{
    qualified_trash_operation, trash_identity_error as unsafe_path, trash_io_error as io_error,
    trash_root, validate_tree,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::validation::LegacyTrash;
use super::{corrupt, io, validate_stored, Record, MAX_JOURNAL_BYTES};
use crate::config::RuntimeConfig;
use crate::failure::Result;

pub(crate) fn validate_inventory(
    bytes: &[u8],
    config: &RuntimeConfig,
    path: &Path,
    temporary: bool,
) -> Result<()> {
    if bytes.len() as u64 > MAX_JOURNAL_BYTES {
        return Err(corrupt("workspace operation journal entry is oversized"));
    }
    let record: Record = serde_json::from_slice(bytes)
        .map_err(|_| corrupt("workspace operation journal payload is invalid"))?;
    let bound = temporary || path == io::journal_path(&config.state_root, &record.operation_id);
    if !cma_runtime::admission::journal_owner(
        record.sandbox_id.as_bytes(),
        config.sandbox_id.as_bytes(),
        bound,
    ) {
        return Err(corrupt("workspace operation journal identity is invalid"));
    }
    validate_stored(&record, &config.home, config.allow_local_git)
}

const RECLAIM_PREFIX: &str = "~reclaim-";
const AUTHORIZATION_PREFIX: &str = ".sweep-";

pub(crate) fn reclaim_path(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unsafe_path)?;
    Ok(path.with_file_name(format!("{RECLAIM_PREFIX}{name}")))
}

fn authorization_path(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unsafe_path)?;
    Ok(path.with_file_name(format!(
        "{AUTHORIZATION_PREFIX}{:x}",
        Sha256::digest(name.as_bytes())
    )))
}

pub(crate) fn has_reclaim_authorization(path: &Path) -> Result<bool> {
    let saved = read_cleanup::<String>(&authorization_path(path)?)?;
    Ok(saved.as_deref() == path.file_name().and_then(|name| name.to_str()))
}

fn reclaim_entry(
    home: &Path,
    root: &Path,
    legacy: Option<&LegacyTrash>,
    entry: &fs::DirEntry,
) -> Result<bool> {
    let name = entry.file_name();
    let name = name.to_str().ok_or_else(unsafe_path)?;
    if name.starts_with(".publish-") {
        super::recover_shared_move(home, root, &entry.path())?;
        return Ok(false);
    }
    if name.starts_with(AUTHORIZATION_PREFIX) {
        clean_sweep_authorization(root, &entry.path())?;
        return Ok(false);
    }
    let predecessor_held = name.starts_with('.');
    if predecessor_held && (legacy.is_none() || name.starts_with(".shared-")) {
        return Ok(false);
    }
    let resuming = name.starts_with(RECLAIM_PREFIX);
    let ready_name = name
        .strip_prefix(RECLAIM_PREFIX)
        .or_else(|| name.strip_prefix('.'))
        .unwrap_or(name);
    let mut fields = ready_name.rsplitn(4, '-');
    let number = |value: Option<&str>| value.and_then(|part| u64::from_str_radix(part, 16).ok());
    let inode = number(fields.next()).ok_or_else(unsafe_path)?;
    let name_device = number(fields.next()).ok_or_else(unsafe_path)?;
    let device = fs::symlink_metadata(home).map_err(io_error)?.dev();
    let digest = fields.next().ok_or_else(unsafe_path)?;
    let operation = fields.next().ok_or_else(unsafe_path)?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(unsafe_path());
    }
    let path = entry.path();
    let mount = fs_durability::mount_identity(root).map_err(io_error)?;
    require_isolated_identity(&path, (device, inode), mount)?;
    if predecessor_held {
        let parent = legacy.ok_or_else(unsafe_path)?.source_parent(
            &path,
            operation,
            digest,
            (name_device, inode),
        )?;
        let Some(parent) = parent else {
            return Ok(false);
        };
        let ancestor = io::existing_trash_source_ancestor(home, &parent)?;
        fs_durability::sync_directory(&ancestor).map_err(io_error)?;
    }
    let isolated = if resuming {
        path.clone()
    } else {
        reclaim_path(&root.join(ready_name))?
    };
    let permit = authorization_path(&isolated)?;
    let isolated_name = isolated
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unsafe_path)?;
    let saved = read_cleanup::<String>(&permit)?;
    if let Some(saved) = saved {
        if !resuming || saved != isolated_name {
            return Err(unsafe_path());
        }
    } else {
        if !predecessor_held {
            authorize_trash_entry(legacy, &path, operation, digest, (name_device, inode))?;
        }
        if !resuming {
            fs_durability::rename_noreplace(&path, &isolated).map_err(io_error)?;
            require_isolated_identity(&isolated, (device, inode), mount)?;
            authorize_trash_entry(legacy, &isolated, operation, digest, (name_device, inode))?;
        }
        save_cleanup(&permit, &isolated_name)?;
    }

    // Repair a parent-sync failure after publication of the authorization.
    fs_durability::sync_directory(root).map_err(io_error)?;
    validate_tree(&isolated, device, mount)?;
    #[cfg(all(test, target_os = "linux"))]
    crate::supervisor::Supervisor::run_workspace_discard_hook(&isolated);
    require_isolated_identity(&isolated, (device, inode), mount)?;
    fs_durability::remove_dir_all(&isolated).map_err(io_error)?;
    fs_durability::remove_file(&permit).map_err(io_error)?;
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

fn normalized_trash_operation(name: &str) -> &str {
    name.strip_prefix("~artifact-")
        .or_else(|| {
            name.strip_prefix("workspace-")
                .and_then(|name| name.split_once('-'))
                .filter(|(digest, _)| digest.len() == 64)
                .map(|(_, operation)| operation)
        })
        .unwrap_or(name)
}

fn authorize_trash_entry(
    legacy: Option<&LegacyTrash>,
    path: &Path,
    operation: &str,
    digest: &str,
    identity: (u64, u64),
) -> Result<()> {
    if qualified_trash_operation(operation, path)?.is_some() {
        return Ok(());
    }
    let legacy = legacy.ok_or_else(unsafe_path)?;
    if legacy
        .source_parent(path, operation, digest, identity)?
        .is_none()
    {
        return Err(unsafe_path());
    }
    Ok(())
}

fn clean_sweep_authorization(root: &Path, permit: &Path) -> Result<()> {
    let Some(name) = read_cleanup::<String>(permit)? else {
        return Ok(());
    };
    if !name.starts_with(RECLAIM_PREFIX)
        || Path::new(&name).file_name().and_then(|part| part.to_str()) != Some(name.as_str())
    {
        return Err(unsafe_path());
    }
    let isolated = root.join(name);
    if authorization_path(&isolated)? != permit {
        return Err(unsafe_path());
    }
    match fs::symlink_metadata(&isolated) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs_durability::remove_file(permit).map_err(io_error)
        }
        Err(error) => Err(io_error(error)),
    }
}

fn require_isolated_identity(path: &Path, identity: (u64, u64), mount: u64) -> Result<()> {
    let current = fs::symlink_metadata(path).map_err(io_error)?;
    if !current.is_dir()
        || (current.dev(), current.ino()) != identity
        || fs_durability::mount_identity(path).map_err(io_error)? != mount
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
        for _ in 0..maximum {
            let Some(entry) = self.entries.as_mut().expect("cursor initialized").next() else {
                self.entries = None;
                break;
            };
            match entry
                .map_err(io_error)
                .and_then(|entry| reclaim_entry(home, &root, legacy, &entry))
            {
                Ok(removed) => reclaimed += usize::from(removed),
                Err(error) => tracing::warn!(code = error.code, "isolated trash entry refused"),
            }
        }
        Ok(reclaimed)
    }
}

/// Each pass joins the blocking work before scheduling another.
pub(crate) async fn run_sweeper(
    home: PathBuf,
    legacy: Option<std::sync::Arc<LegacyTrash>>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    const BATCH_SIZE: usize = 8;
    let mut cursor = SweepCursor::default();
    loop {
        if *shutdown.borrow() {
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
                if result.is_err() || *shutdown.borrow() { break; }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_source::trash::OwnedPath;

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
