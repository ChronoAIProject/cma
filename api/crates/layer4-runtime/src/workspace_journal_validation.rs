use sha2::{Digest, Sha256};
use std::path::Path;

use super::{corrupt, Record};
use crate::config::RuntimeConfig;
use crate::failure::Result;

pub(super) fn validate_request_and_receipt(
    record: &Record,
    home: &Path,
    allow_local_git: bool,
) -> Result<()> {
    let valid = match record.kind.as_str() {
        "prepare" => {
            serde_json::from_value::<layer3_adapter::WorkspaceRequest>(record.request.clone())
                .is_ok_and(|request| {
                    valid_prepare_request(&request, record, allow_local_git)
                        && receipt_is_absent_or(record, |value| {
                            serde_json::from_value::<layer3_adapter::WorkspaceReceipt>(
                                value.clone(),
                            )
                            .is_ok_and(|receipt| valid_workspace_receipt(&request, &receipt, home))
                        })
                })
        }
        "setup" => {
            serde_json::from_value::<layer3_adapter::WorkspaceSetupRequest>(record.request.clone())
                .is_ok_and(|request| {
                    valid_setup_request(&request, record)
                        && receipt_is_absent_or(record, |value| {
                            serde_json::from_value::<layer3_adapter::SetupReceipt>(value.clone())
                                .is_ok_and(|receipt| valid_setup_receipt(&request, &receipt))
                        })
                })
        }
        "remove" => {
            serde_json::from_value::<layer3_adapter::WorkspaceRemoveRequest>(record.request.clone())
                .is_ok_and(|request| {
                    valid_remove_request(&request, record)
                        && receipt_is_absent_or(record, |value| {
                            serde_json::from_value::<layer3_adapter::WorkspaceRemoveReceipt>(
                                value.clone(),
                            )
                            .is_ok_and(|receipt| valid_remove_receipt(&request, &receipt))
                        })
                })
        }
        _ => false,
    };
    valid
        .then_some(())
        .ok_or_else(|| corrupt("workspace journal request or receipt is invalid"))
}

fn valid_prepare_request(
    request: &layer3_adapter::WorkspaceRequest,
    record: &Record,
    allow_local_git: bool,
) -> bool {
    request_identity_matches(
        request.workspace_id.as_str(),
        &request.operation_id,
        &request.request_sha256,
        request.has_valid_sha256(),
        record,
    ) && crate::paths::safe_component(&request.name, "workspace name").is_ok()
        && crate::workspace_source::validate_clone_depth(request.clone_depth).is_ok()
        && match &request.source {
            layer3_adapter::WorkspaceSource::Clone { url, reference } => {
                crate::workspace_source::validate_clone_url(url, allow_local_git).is_ok()
                    && reference.as_deref().is_none_or(|reference| {
                        crate::paths::validate_selector(reference, "clone reference").is_ok()
                    })
            }
            layer3_adapter::WorkspaceSource::RepositorySnapshot { url, reference } => {
                crate::workspace_source::validate_clone_url(url, false).is_ok()
                    && reference.as_deref().is_none_or(|reference| {
                        crate::paths::validate_selector(reference, "repository ref").is_ok()
                    })
            }
            layer3_adapter::WorkspaceSource::PublicRepositorySnapshot { url, commit } => {
                layer3_adapter::public_repository_archive_url(url, commit).is_some()
            }
            layer3_adapter::WorkspaceSource::Init => true,
        }
}

fn valid_setup_request(request: &layer3_adapter::WorkspaceSetupRequest, record: &Record) -> bool {
    request_identity_matches(
        request.workspace_id.as_str(),
        &request.operation_id,
        &request.request_sha256,
        request.has_valid_sha256(),
        record,
    ) && crate::paths::safe_component(&request.name, "workspace name").is_ok()
        && crate::command::CommandLimits::install(
            request.timeout_seconds,
            request.total_timeout_seconds,
            request.output_limit_bytes,
        )
        .is_ok()
        && crate::command::validate_commands(&request.commands).is_ok()
}

fn valid_remove_request(request: &layer3_adapter::WorkspaceRemoveRequest, record: &Record) -> bool {
    request_identity_matches(
        request.workspace_id.as_str(),
        &request.operation_id,
        &request.request_sha256,
        request.has_valid_sha256(),
        record,
    ) && crate::paths::safe_component(&request.name, "workspace name").is_ok()
}

fn request_identity_matches(
    workspace_id: &str,
    operation_id: &str,
    request_sha256: &str,
    digest_valid: bool,
    record: &Record,
) -> bool {
    workspace_id == record.workspace_id
        && operation_id == record.operation_id
        && request_sha256 == record.request_sha256
        && digest_valid
}

fn receipt_is_absent_or(
    record: &Record,
    validate: impl FnOnce(&serde_json::Value) -> bool,
) -> bool {
    record.receipt.as_ref().is_none_or(validate)
}

fn valid_workspace_receipt(
    request: &layer3_adapter::WorkspaceRequest,
    receipt: &layer3_adapter::WorkspaceReceipt,
    home: &Path,
) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
        && receipt.name == request.name
        && Path::new(&receipt.path) == home.join(&request.name)
        && valid_commit(&receipt.resolved_commit)
        && match request.source {
            layer3_adapter::WorkspaceSource::RepositorySnapshot { .. } => {
                receipt.source_commit.as_deref().is_some_and(valid_commit)
            }
            layer3_adapter::WorkspaceSource::PublicRepositorySnapshot { ref commit, .. } => {
                receipt.source_commit.as_ref() == Some(commit)
            }
            _ => receipt.source_commit.is_none(),
        }
}

fn valid_setup_receipt(
    request: &layer3_adapter::WorkspaceSetupRequest,
    receipt: &layer3_adapter::SetupReceipt,
) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
        && receipt.commands.len() == request.commands.len()
        && receipt.commands.iter().enumerate().all(|(index, receipt)| {
            receipt.index == u32::try_from(index).unwrap_or(u32::MAX)
                && receipt.exit_code == 0
                && lower_sha256(&receipt.stdout_sha256)
                && lower_sha256(&receipt.stderr_sha256)
        })
}

fn valid_remove_receipt(
    request: &layer3_adapter::WorkspaceRemoveRequest,
    receipt: &layer3_adapter::WorkspaceRemoveReceipt,
) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace_id == request.workspace_id
}

fn valid_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(lower_hex)
}

pub(super) fn lower_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(lower_hex)
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

pub(crate) struct LegacyTrash {
    pub config: RuntimeConfig,
    pub indexed: Option<IndexedTrashLedger>,
}

pub(crate) struct IndexedTrashLedger {
    pub store_id: String,
    pub verify: Box<dyn Fn() -> Result<()> + Send + Sync>,
}

impl LegacyTrash {
    pub(super) fn authorizes(
        &self,
        path: &Path,
        operation: &str,
        digest: &str,
        identity: (u64, u64),
    ) -> Result<bool> {
        crate::persistent_home::verify(&self.config)?;
        if crate::workspace_removal_paths::artifact_workspace(path)
            .ok()
            .flatten()
            .as_deref()
            == Some(operation)
            && historical_trash_authorized(&self.config, operation, digest)?
        {
            return Ok(true);
        }
        let Some(indexed) = &self.indexed else {
            return Ok(false);
        };
        indexed.read(&self.config, |db| {
            legacy_trash_authorized(db, &self.config.home, path, operation, digest, identity)
        })
    }
}

impl IndexedTrashLedger {
    fn read(
        &self,
        config: &RuntimeConfig,
        authorize: impl FnOnce(&rusqlite::Connection) -> Result<bool>,
    ) -> Result<bool> {
        use rusqlite::{Connection, OpenFlags};

        let invalid = crate::workspace_removal_paths::trash_identity_error;
        let sqlite_error = |_| invalid();
        (self.verify)()?;
        let path = config.state_root.join("mutation-ledger-v2/ledger.sqlite3");
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(sqlite_error)?;
        db.busy_timeout(std::time::Duration::ZERO)
            .map_err(sqlite_error)?;
        db.pragma_update(None, "trusted_schema", false)
            .map_err(sqlite_error)?;
        let snapshot = db.transaction().map_err(sqlite_error)?;
        let (store, sandbox, home): (Vec<u8>, String, String) = snapshot
            .query_row(
                "SELECT store_id,sandbox,home FROM metadata WHERE singleton=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(sqlite_error)?;
        if uuid::Uuid::from_slice(&store)
            .map_err(|_| invalid())?
            .to_string()
            != self.store_id
            || sandbox != config.sandbox_id
            || Some(home.as_str()) != config.home_identity.as_deref()
        {
            return Err(invalid());
        }
        let authorized = authorize(&snapshot)?;
        (self.verify)()?;
        Ok(authorized)
    }
}

fn historical_trash_authorized(
    config: &RuntimeConfig,
    workspace: &str,
    digest: &str,
) -> Result<bool> {
    for file in super::io::scan(&config.state_root)? {
        let record = file.record;
        if record.workspace_id != workspace
            || record.kind != "remove"
            || record.status != super::Status::Completed
            || record.sandbox_id != config.sandbox_id
            || file.path != super::io::journal_path(&config.state_root, &record.operation_id)
        {
            continue;
        }
        super::validate_stored(&record, &config.home, config.allow_local_git)?;
        let request: layer3_adapter::WorkspaceRemoveRequest =
            serde_json::from_value(record.request)
                .map_err(|_| corrupt("historical removal request cannot be decoded"))?;
        if [
            Path::new(&request.name).to_owned(),
            Path::new(".cma/preparing").join(workspace),
            Path::new(".cma/removing").join(workspace),
        ]
        .iter()
        .any(|source| path_digest_matches(source, digest))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Corroborate a predecessor trash key with an exact, retained indexed receipt.
/// Each lookup is bounded by the operation index and the per-scope receipt cap.
fn legacy_trash_authorized(
    db: &rusqlite::Connection,
    home: &Path,
    path: &Path,
    operation: &str,
    source_digest: &str,
    identity: (u64, u64),
) -> Result<bool> {
    use layer3_adapter::wire::v4::{PurgeAgentSlotReceipt, RemoveWorkspaceReceipt};
    use rusqlite::OptionalExtension;
    use serde_json::Value;

    let storage_error = |_| crate::workspace_removal_paths::trash_identity_error();
    let entry: Option<(String, String, Vec<u8>, Vec<u8>)> = db
        .query_row(
            "SELECT scope,action,outcome,fingerprint FROM mutation_receipts
             WHERE operation=? AND generation=zeroblob(8) AND state IN (2,3)",
            [operation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(storage_error)?;
    let Some((scope, action, outcome, fingerprint)) = entry else {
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
            removal_source_matches(db, &scope, &receipt.workspace_id, source_digest)
        }
        "initialize_workspace"
            if outcome["kind"] == "failed"
                && outcome["code"] == "workspace_initialize_discarded"
                && scope_value["kind"] == "workspace" =>
        {
            Ok(workspace.is_some()
                && lineage()?.as_deref() == workspace
                && crate::workspace_removal_intent::legacy_discard_isolated(
                    home,
                    operation,
                    identity,
                    &fingerprint,
                    source_digest,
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
