//! A current-observation removal must never become an uncredentialed startup
//! recovery effect. The canonical legacy journal remains the prepare barrier.
use crate::{
    config::RuntimeConfig,
    failure::{Result, RuntimeError},
};
use cma_runtime_wire::wire::v4::{InitializeWorkspacePayload, InitializeWorkspaceStage};
use cma_runtime_wire::workspace::WorkspaceRemoveRequest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

use crate::paths::path_is_directory;
use crate::workspace_source::staging::{clear_unrecorded, ensure_directory, exists, Checkpoint};
use crate::workspace_source::{
    discard_unconfirmed, read_staging_json, require_unpublished_workspace, staging_digest, trash,
    validate_staging_request, verified_discard_checkout,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StagingIntent {
    pub(crate) rt_op_id: String,
    pub(crate) request_sha256: String,
    #[serde(default)]
    pub(crate) tracks_setup: bool,
}

impl StagingIntent {
    pub(crate) fn matches(&self, operation: &str, digest: &str) -> bool {
        self.rt_op_id == operation && self.request_sha256 == digest
    }
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum DiscardRecord {
    Tracked(TrackedDiscard),
    Legacy(StagingIntent),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TrackedDiscard {
    intent: StagingIntent,
    checkout: DiscardCheckout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_name: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "state", deny_unknown_fields)]
enum DiscardCheckout {
    Pending { identity: (u64, u64) },
    Isolated { identity: (u64, u64) },
    Absent,
}

impl DiscardRecord {
    pub(crate) fn matches(&self, intent: &StagingIntent) -> bool {
        let saved = match self {
            Self::Tracked(record) => &record.intent,
            Self::Legacy(saved) => saved,
        };
        saved.matches(&intent.rt_op_id, &intent.request_sha256)
    }

    pub(crate) fn identity(&self) -> Option<(u64, u64)> {
        match self {
            Self::Tracked(TrackedDiscard {
                checkout:
                    DiscardCheckout::Pending { identity } | DiscardCheckout::Isolated { identity },
                ..
            }) => Some(*identity),
            _ => None,
        }
    }

    pub(crate) fn tracked(&self) -> bool {
        matches!(self, Self::Tracked(_))
    }

    pub(crate) fn finished(&self) -> bool {
        matches!(
            self,
            Self::Tracked(TrackedDiscard {
                checkout: DiscardCheckout::Isolated { .. } | DiscardCheckout::Absent,
                ..
            })
        )
    }
}

pub(crate) fn read_cleanup<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    read_staging_json(path).map_err(|error| discard_unconfirmed(error.detail))
}

fn save_discard(
    path: &Path,
    intent: &StagingIntent,
    checkout: DiscardCheckout,
    source: &Path,
) -> Result<()> {
    let record = TrackedDiscard {
        intent: intent.clone(),
        checkout,
        source_name: source
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned),
    };
    save_cleanup(path, &record)
}

/// The isolated staging checkpoint binds this operation to the checkout inode.
pub(crate) fn legacy_discard_isolated(
    home: &Path,
    operation: &str,
    identity: (u64, u64),
    fingerprint: &[u8],
    source_digest: &str,
) -> Result<bool> {
    let relative = Path::new(".cma/staging").join(operation);
    let directory = home.join(&relative);
    if !exists(&directory)? {
        return Ok(false);
    }
    crate::workspace_removal_paths::checked_directory(home, &relative)?;
    let intent = read_cleanup::<StagingIntent>(&directory.join("intent.json"))?;
    let discard = read_cleanup::<DiscardRecord>(&directory.join("discarded.json"))?;
    if fingerprint.len() != 32 {
        return Ok(false);
    }
    let admitted: String = fingerprint
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let (Some(intent), Some(DiscardRecord::Tracked(discard))) = (intent, discard) else {
        return Ok(false);
    };
    if let Some(name) = &discard.source_name {
        crate::paths::safe_component(name, "discarded checkout name")?;
        let source = relative.join("checkout").join(name);
        if format!(
            "{:x}",
            Sha256::digest(source.as_os_str().as_encoded_bytes())
        ) != source_digest
        {
            return Ok(false);
        }
    }
    // The predecessor did not store the checkout name. Its exact isolated
    // inode and admitted fingerprint provide the proof for those records.
    Ok(intent.matches(operation, &admitted)
        && discard.intent.matches(operation, &admitted)
        && matches!(discard.checkout, DiscardCheckout::Isolated { identity: saved } if saved == identity))
}

pub(crate) fn save_cleanup(path: &Path, record: &impl Serialize) -> Result<()> {
    let bytes =
        serde_json::to_vec(record).map_err(|error| discard_unconfirmed(error.to_string()))?;
    crate::fs_durability::write_atomic(path, &bytes)
        .map_err(|error| discard_unconfirmed(error.to_string()))
}

/// Held entries cannot be swept until the durable record authorizes release.
pub(crate) fn settle_discard(
    home: &Path,
    payload: &InitializeWorkspacePayload,
    marker: &Path,
    intent: &StagingIntent,
    record: Option<&DiscardRecord>,
    source: Option<trash::OwnedPath>,
    checkpoint: Option<(u64, u64)>,
) -> Result<()> {
    let operation = &intent.rt_op_id;
    let checkout = marker
        .parent()
        .expect("discard directory")
        .join("checkout")
        .join(&payload.workspace.name);
    let checkout = checkout.as_path();
    let workspace_id = &payload.workspace.workspace_id;
    if let Some(record) = record {
        if record.finished() {
            if source.is_some() {
                return Err(discard_unconfirmed("checkout reappeared after discard"));
            }
            if let Some(identity) = record.identity() {
                let target = trash::OwnedPath::expected(home, checkout, identity)?;
                return trash::release_held_trash(home, &target, operation, workspace_id);
            }
            return Ok(());
        }
        if let Some(identity) = record.identity() {
            let target = trash::OwnedPath::expected(home, checkout, identity)?;
            return finish_discard(home, checkout, marker, intent, &target, workspace_id);
        }
        let identity = checkpoint
            .ok_or_else(|| discard_unconfirmed("legacy discard has no checkout identity"))?;
        if source.is_none() {
            let target = trash::OwnedPath::expected(home, checkout, identity)?;
            if !trash::has_legacy_trash_entry(home, &target, operation, workspace_id)? {
                return Err(discard_unconfirmed("legacy isolation cannot be verified"));
            }
            save_discard(
                marker,
                intent,
                DiscardCheckout::Isolated { identity },
                checkout,
            )?;
            return trash::release_held_trash(home, &target, operation, workspace_id);
        }
    }
    let Some(target) = source else {
        if checkpoint.is_some() {
            return Err(discard_unconfirmed(
                "checkout is absent without discard evidence",
            ));
        }
        return save_discard(marker, intent, DiscardCheckout::Absent, checkout);
    };
    let identity = target.identity();
    save_discard(
        marker,
        intent,
        DiscardCheckout::Pending { identity },
        checkout,
    )?;
    finish_discard(home, checkout, marker, intent, &target, workspace_id)
}

fn finish_discard(
    home: &Path,
    checkout: &Path,
    marker: &Path,
    intent: &StagingIntent,
    target: &trash::OwnedPath,
    workspace_id: &str,
) -> Result<()> {
    let operation = &intent.rt_op_id;
    let identity = target.identity();
    trash::hold_in_trash(home, target, operation, workspace_id)?;
    if exists(checkout)? {
        return Err(discard_unconfirmed("checkout reappeared during discard"));
    }
    save_discard(
        marker,
        intent,
        DiscardCheckout::Isolated { identity },
        checkout,
    )?;
    trash::release_held_trash(home, target, operation, workspace_id)
}

/// Call with the matching admitted request while holding the workspace guard.
pub(crate) fn can_discard_without_setup_join(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> bool {
    verify_discard_evidence(config, payload).unwrap_or(false)
}

fn verify_discard_evidence(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> Result<bool> {
    let cma = config.home.join(".cma");
    let staging = cma.join("staging");
    let directory = staging.join(&payload.rt_op_id);
    let checkout_root = directory.join("checkout");
    if ![&config.home, &cma, &staging, &directory, &checkout_root]
        .into_iter()
        .all(|path| path_is_directory(path))
    {
        return Ok(false);
    }
    let intent = cleanup_intent(&directory, payload)?;
    let discard = read_cleanup::<DiscardRecord>(&directory.join("discarded.json"))?;
    let checkout = checkout_root.join(&payload.workspace.name);
    let checkpoint = cleanup_checkpoint(&directory, payload, &intent)?;
    if let Some(record) = discard {
        require_unpublished_workspace(config, payload)?;
        if !record.matches(&intent) {
            return Ok(false);
        }
        let identity = record
            .identity()
            .or_else(|| checkpoint.as_ref().map(Checkpoint::identity));
        if exists(&checkout)? {
            return Ok(record.tracked()
                && !record.finished()
                && identity.is_some_and(|id| {
                    verified_discard_checkout(
                        &config.home,
                        &checkout,
                        &payload.workspace.workspace_id,
                        Some(id),
                    )
                    .is_ok()
                }));
        }
        if record.tracked() {
            return Ok(true);
        }
        if let Some(identity) = identity {
            let target = trash::OwnedPath::expected(&config.home, &checkout, identity)?;
            return trash::has_legacy_trash_entry(
                &config.home,
                &target,
                &payload.rt_op_id,
                &payload.workspace.workspace_id,
            );
        }
        return Ok(false);
    }
    let setup_started = read_cleanup::<StagingIntent>(&directory.join("setup-started.json"))?;
    // No setup command starts before its checkpoint is saved.
    let setup_unstarted = intent.tracks_setup || payload.setup.commands.is_empty();
    Ok(setup_started.is_none()
        && checkpoint.map_or(setup_unstarted, |stage| {
            stage.operation.stage == InitializeWorkspaceStage::Cloned
                && !stage.setup_running
                && verified_discard_checkout(
                    &config.home,
                    &checkout,
                    &payload.workspace.workspace_id,
                    Some(stage.identity()),
                )
                .is_ok()
        }))
}

fn cleanup_intent(directory: &Path, payload: &InitializeWorkspacePayload) -> Result<StagingIntent> {
    let intent = read_cleanup::<StagingIntent>(&directory.join("intent.json"))?
        .ok_or_else(|| discard_unconfirmed("staging intent is missing"))?;
    if !intent.matches(&payload.rt_op_id, &staging_digest(payload)?) {
        return Err(discard_unconfirmed(
            "staging intent belongs to a different request",
        ));
    }
    Ok(intent)
}

fn cleanup_checkpoint(
    directory: &Path,
    payload: &InitializeWorkspacePayload,
    intent: &StagingIntent,
) -> Result<Option<Checkpoint>> {
    let checkpoint = read_cleanup::<Checkpoint>(&directory.join("stage.json"))?;
    if let Some(checkpoint) = &checkpoint {
        checkpoint
            .validate(&payload.setup)
            .map_err(|error| discard_unconfirmed(error.detail))?;
        if !intent.matches(&checkpoint.operation.rt_op_id, &checkpoint.request_sha256)
            || checkpoint.operation.stage == InitializeWorkspaceStage::Published
        {
            return Err(discard_unconfirmed(
                "cannot discard a foreign or published workspace checkpoint",
            ));
        }
    }
    Ok(checkpoint)
}

/// Call with proven setup writer absence while holding the workspace guard.
pub(crate) fn discard(config: &RuntimeConfig, payload: &InitializeWorkspacePayload) -> Result<()> {
    validate_staging_request(payload)?;
    require_unpublished_workspace(config, payload)?;
    let directory = config.home.join(".cma/staging").join(&payload.rt_op_id);
    let checkout_root = directory.join("checkout");
    for path in [
        config.home.join(".cma"),
        config.home.join(".cma/staging"),
        directory.clone(),
        checkout_root.clone(),
    ] {
        ensure_directory(&config.home, &path).map_err(|error| discard_unconfirmed(error.detail))?;
    }
    let intent = cleanup_intent(&directory, payload)?;
    let marker = directory.join("discarded.json");
    let discarded = read_cleanup::<DiscardRecord>(&marker)?;
    if discarded
        .as_ref()
        .is_some_and(|record| !record.matches(&intent))
    {
        return Err(discard_unconfirmed("discard record is foreign"));
    }
    let checkpoint =
        cleanup_checkpoint(&directory, payload, &intent)?.map(|stage| stage.identity());
    let recorded = discarded.as_ref().and_then(DiscardRecord::identity);
    if matches!((recorded, checkpoint), (Some(left), Some(right)) if left != right) {
        return Err(discard_unconfirmed(
            "discard does not match the checkpoint identity",
        ));
    }
    let checkout = checkout_root.join(&payload.workspace.name);
    // No setup command starts before its checkpoint is saved.
    if discarded.is_none()
        && checkpoint.is_none()
        && !exists(&directory.join("setup-started.json"))?
        && (intent.tracks_setup || payload.setup.commands.is_empty())
    {
        clear_unrecorded(&config.home, &checkout, &payload.rt_op_id)
            .map_err(|error| discard_unconfirmed(error.detail))?;
    }
    let has_checkout = exists(&checkout)?;
    if recorded.is_none() && !has_checkout {
        let absent_record = discarded.as_ref().is_some_and(DiscardRecord::finished);
        if (absent_record && checkpoint.is_some())
            || ((discarded.is_none() || absent_record)
                && exists(&directory.join("setup-started.json"))?)
        {
            return Err(discard_unconfirmed(
                "checkout absence conflicts with staging evidence",
            ));
        }
    }
    let source = has_checkout
        .then(|| {
            verified_discard_checkout(
                &config.home,
                &checkout,
                &payload.workspace.workspace_id,
                recorded.or(checkpoint),
            )
        })
        .transpose()?;
    settle_discard(
        &config.home,
        payload,
        &marker,
        &intent,
        discarded.as_ref(),
        source,
        checkpoint,
    )
    .map_err(|error| discard_unconfirmed(error.detail))?;
    require_unpublished_workspace(config, payload)
}

fn path(config: &RuntimeConfig, request: &WorkspaceRemoveRequest) -> std::path::PathBuf {
    config
        .state_root
        .join("workspace-removal-current-v1")
        .join(format!(
            "{}.json",
            crate::command::hex(&Sha256::digest(request.operation_id.as_bytes()))
        ))
}

pub(crate) fn requires_current(
    config: &RuntimeConfig,
    request: &WorkspaceRemoveRequest,
) -> Result<bool> {
    let path = path(config, request);
    let parent = path.parent().expect("intent directory");
    match std::fs::symlink_metadata(parent) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        _ => return Err(invalid()),
    }
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Ok(metadata)
            if metadata.is_file()
                && !metadata.file_type().is_symlink()
                && metadata.len() <= 4096 => {}
        _ => return Err(invalid()),
    }
    let saved: WorkspaceRemoveRequest =
        serde_json::from_slice(&std::fs::read(path).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
    if saved != *request || !saved.has_valid_sha256() {
        return Err(invalid());
    }
    Ok(true)
}

#[cfg(test)]
pub(crate) fn record(config: &RuntimeConfig, request: &WorkspaceRemoveRequest) -> Result<()> {
    if requires_current(config, request)? {
        return Ok(());
    }
    let path = path(config, request);
    crate::fs_durability::create_dir_all(path.parent().expect("intent directory"))
        .map_err(|_| invalid())?;
    let bytes = serde_json::to_vec(request).map_err(|_| invalid())?;
    crate::fs_durability::write(&path, &bytes).map_err(|_| invalid())
}

fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_removal_intent_invalid",
        "current Workspace removal intent is missing, unsafe or inconsistent",
    )
}
