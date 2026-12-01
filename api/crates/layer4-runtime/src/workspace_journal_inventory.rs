//! Validate offline journal entries and corroborate ownership of retired trash.
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fs_durability;
use crate::workspace_removal_intent::{read_cleanup, save_cleanup};
use crate::workspace_removal_paths::{
    qualified_trash_operation, trash_identity_error as unsafe_path, trash_io_error as io_error,
    trash_root, validate_tree,
};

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
    if record.sandbox_id != config.sandbox_id
        || (!temporary && path != io::journal_path(&config.state_root, &record.operation_id))
    {
        return Err(corrupt("workspace operation journal identity is invalid"));
    }
    validate_stored(&record, &config.home, config.allow_local_git)
}

/// Corroborate a predecessor trash key with an exact, retained indexed receipt.
/// Each lookup is bounded by the operation index and the per-scope receipt cap.
fn legacy_trash_authorized(
    database: &Path,
    home: &Path,
    path: &Path,
    operation: &str,
    source_digest: &str,
    identity: (u64, u64),
) -> Result<bool> {
    use layer3_adapter::wire::v4::{PurgeAgentSlotReceipt, RemoveWorkspaceReceipt};
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    use serde_json::Value;

    let storage_error = |_| crate::workspace_removal_paths::trash_identity_error();
    let db = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(storage_error)?;
    db.busy_timeout(std::time::Duration::ZERO)
        .map_err(storage_error)?;
    let entry: Option<(String, String, Vec<u8>)> = db
        .query_row(
            "SELECT scope,action,outcome FROM mutation_receipts
             WHERE operation=? AND generation=zeroblob(8) AND state IN (2,3)",
            [operation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(storage_error)?;
    let Some((scope, action, outcome)) = entry else {
        return Ok(false);
    };
    let Ok(scope_value) = serde_json::from_str::<Value>(&scope) else {
        return Ok(false);
    };
    let Ok(outcome) = serde_json::from_slice::<Value>(&outcome) else {
        return Ok(false);
    };
    let workspace = scope_value["workspace"].as_str();
    let lineage = || crate::workspace_removal_paths::artifact_workspace(path);
    match action.as_str() {
        "remove_workspace"
            if outcome["kind"] == "completed" && scope_value["kind"] == "workspace" =>
        {
            let Ok(receipt) =
                serde_json::from_value::<RemoveWorkspaceReceipt>(outcome["receipt"].clone())
            else {
                return Ok(false);
            };
            if receipt.rt_op_id != operation
                || workspace != Some(receipt.workspace_id.as_str())
                || lineage()?.as_deref() != workspace
            {
                return Ok(false);
            }
            removal_source_matches(&db, &scope, &receipt.workspace_id, source_digest)
        }
        "initialize_workspace"
            if outcome["kind"] == "failed"
                && outcome["code"] == "workspace_initialize_discarded"
                && scope_value["kind"] == "workspace" =>
        {
            Ok(workspace.is_some()
                && lineage()?.as_deref() == workspace
                && crate::workspace_removal_intent::legacy_discard_isolated(
                    home, operation, identity,
                )?)
        }
        "purge_agent_slot"
            if outcome["kind"] == "completed" && scope_value["kind"] == "agent_slot" =>
        {
            let Ok(receipt) =
                serde_json::from_value::<PurgeAgentSlotReceipt>(outcome["receipt"].clone())
            else {
                return Ok(false);
            };
            let slot = receipt.slot.as_str();
            crate::paths::safe_component(slot, "legacy agent slot")?;
            let source = Path::new(".cma/agents").join(slot).join("home");
            Ok(receipt.rt_op_id == operation
                && scope_value["slot"] == slot
                && path_digest_matches(&source, source_digest))
        }
        _ => Ok(false),
    }
}

fn removal_source_matches(
    db: &rusqlite::Connection,
    scope: &str,
    workspace_id: &str,
    digest: &str,
) -> Result<bool> {
    use layer3_adapter::wire::v4::{BootstrapRuntimeReceipt, InitializeWorkspaceReceipt};

    let storage_error = |_| crate::workspace_removal_paths::trash_identity_error();
    let mut query = db
        .prepare(
            "SELECT action, outcome FROM mutation_receipts
         WHERE scope IN (?1, '{\"kind\":\"sandbox\"}') AND state=2
           AND ((scope=?1 AND action='initialize_workspace')
             OR (scope='{\"kind\":\"sandbox\"}' AND action='bootstrap'))
         ORDER BY terminal_rank DESC LIMIT 512",
        )
        .map_err(storage_error)?;
    let mut rows = query.query([scope]).map_err(storage_error)?;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let action: String = row.get(0).map_err(storage_error)?;
        let bytes: Vec<u8> = row.get(1).map_err(storage_error)?;
        let Ok(outcome) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let receipt = outcome["receipt"].clone();
        let workspace = if action == "bootstrap" {
            serde_json::from_value::<BootstrapRuntimeReceipt>(receipt)
                .map(|value| value.default_workspace)
        } else {
            serde_json::from_value::<InitializeWorkspaceReceipt>(receipt)
                .map(|value| value.workspace)
        };
        if workspace.is_ok_and(|value| {
            value.workspace_id == workspace_id
                && crate::paths::safe_component(&value.name, "legacy workspace name").is_ok()
                && path_digest_matches(Path::new(&value.name), digest)
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn path_digest_matches(relative: &Path, digest: &str) -> bool {
    format!(
        "{:x}",
        Sha256::digest(relative.as_os_str().as_encoded_bytes())
    ) == digest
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
    database: Option<&Path>,
    entry: &fs::DirEntry,
) -> Result<bool> {
    let name = entry.file_name();
    let name = name.to_str().ok_or_else(unsafe_path)?;
    if name.starts_with(AUTHORIZATION_PREFIX) {
        clean_sweep_authorization(root, &entry.path())?;
        return Ok(false);
    }
    if name.starts_with('.') {
        return Ok(false);
    }
    let resuming = name.starts_with(RECLAIM_PREFIX);
    let ready_name = name.strip_prefix(RECLAIM_PREFIX).unwrap_or(name);
    let mut fields = ready_name.rsplitn(4, '-');
    let number = |value: Option<&str>| value.and_then(|part| u64::from_str_radix(part, 16).ok());
    let inode = number(fields.next()).ok_or_else(unsafe_path)?;
    let device = number(fields.next()).ok_or_else(unsafe_path)?;
    let digest = fields.next().ok_or_else(unsafe_path)?;
    let operation = fields.next().ok_or_else(unsafe_path)?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(unsafe_path());
    }
    let path = entry.path();
    let mount = fs_durability::mount_identity(root).map_err(io_error)?;
    require_isolated_identity(&path, (device, inode), mount)?;
    let isolated = if resuming {
        path.clone()
    } else {
        reclaim_path(&path)?
    };
    let permit = authorization_path(&isolated)?;
    let isolated_name = isolated
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(unsafe_path)?;
    let saved = read_cleanup::<String>(&permit)?;
    let operation_id = if let Some(saved) = saved {
        if !resuming || saved != isolated_name {
            return Err(unsafe_path());
        }
        operation
    } else {
        let operation_id =
            authorize_trash_entry(home, database, &path, operation, digest, (device, inode))?;
        if !resuming {
            fs_durability::rename_noreplace(&path, &isolated).map_err(io_error)?;
            require_isolated_identity(&isolated, (device, inode), mount)?;
            authorize_trash_entry(
                home,
                database,
                &isolated,
                operation,
                digest,
                (device, inode),
            )?;
        }
        save_cleanup(&permit, &isolated_name)?;
        operation_id
    };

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
        operation_id,
        device,
        inode,
        outcome = "reclaimed",
        "isolated directory reclaimed"
    );
    Ok(true)
}

fn authorize_trash_entry<'a>(
    home: &Path,
    database: Option<&Path>,
    path: &Path,
    operation: &'a str,
    digest: &str,
    identity: (u64, u64),
) -> Result<&'a str> {
    if let Some(operation) = qualified_trash_operation(operation, path)? {
        return Ok(operation);
    }
    let database = database.ok_or_else(unsafe_path)?;
    if !legacy_trash_authorized(database, home, path, operation, digest, identity)? {
        return Err(unsafe_path());
    }
    Ok(operation)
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
        database: Option<&Path>,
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
                .and_then(|entry| reclaim_entry(home, &root, database, &entry))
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
    database: Option<PathBuf>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    const BATCH_SIZE: usize = 8;
    let mut cursor = SweepCursor::default();
    loop {
        if *shutdown.borrow() {
            break;
        }
        let path = home.clone();
        let database = database.clone();
        match tokio::task::spawn_blocking(move || {
            let result = cursor.sweep_with_legacy(&path, database.as_deref(), BATCH_SIZE);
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
