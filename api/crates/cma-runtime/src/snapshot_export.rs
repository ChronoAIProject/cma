//! Offline archive export. No supervisor, Agent, credential or network service starts.

use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::paths::path_parts;
use cma_runtime::filesystem_rules::{
    checkpoint_capture_source, descriptor_file_version_matches, snapshot_export_arguments,
    snapshot_export_home, snapshot_export_mount, snapshot_export_separate, snapshot_export_slot,
    snapshot_export_source, HomeParent, SnapshotExportMount,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotExportConversation, MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
};
use layer3_adapter::{HomeSnapshotExportReceipt, HomeSnapshotExportRequest};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "snapshot_export_io.rs"]
mod io;
use io::invalid;

// formal: core — Require exact CLI arity before touching the projected request. | filesystem_rules::snapshot_export_arguments
pub(crate) async fn run(arguments: &[std::ffi::OsString]) -> Result<()> {
    if !snapshot_export_arguments(arguments.len()) {
        return Err(invalid(
            "snapshot export requires a request file and an existing output directory",
        ));
    }
    let request_path = PathBuf::from(&arguments[0]);
    let output = PathBuf::from(&arguments[1]);
    let request: HomeSnapshotExportRequest = io::read_projected(&request_path)?
        .ok_or_else(|| invalid("snapshot export request is missing"))?;
    request
        .validate()
        .map_err(|_| invalid("snapshot export request is invalid"))?;
    let config = source_config(&request)?;
    let source = ReadOnlySource::open(config, &output)?;
    let receipt = tokio::task::spawn_blocking(move || export(&source, &request, &output))
        .await
        .map_err(|_| invalid("snapshot export task did not complete"))??;
    tracing::info!(
        archive_bytes = receipt.archive_bytes,
        conversations = receipt.conversations.len(),
        "immutable home export completed"
    );
    Ok(())
}

// formal: core — Validate the sandbox component before forming the offline Runtime paths. | decisions::safe_component
fn source_config(request: &HomeSnapshotExportRequest) -> Result<RuntimeConfig> {
    let sandbox_id = &request.snapshot.home.request.sandbox_id;
    crate::paths::safe_component(sandbox_id, "snapshot sandbox id")?;
    Ok(RuntimeConfig {
        bind: "127.0.0.1:0".parse().expect("literal loopback address"),
        sandbox_id: sandbox_id.clone(),
        generation: request.runtime_generation,
        home_identity: Some(
            request
                .snapshot
                .home
                .identity()
                .map_err(|_| invalid("snapshot home identity is invalid"))?,
        ),
        home: PathBuf::from("/home/cma"),
        state_root: PathBuf::from("/var/lib/cma-runtime").join(sandbox_id),
        // Hosted persistent homes place TMPDIR on the same disk as home and
        // runtime state. Historical installation journals live beneath it;
        // the export output must never stand in for that captured authority.
        checkpoint_root: PathBuf::from("/var/lib/cma-transfer/cma-checkpoints"),
        install_env: BTreeMap::new(),
        process_env: BTreeMap::new(),
        model_proxy: None,
        model_credit_required: false,
        platform_proxy: None,
        tool_proxy: None,
        github_proxy: None,
        desktop_supervision_enabled: false,
        nyxid_url: None,
        allow_local_git: false,
        machine_included: false,
        extended_desktop_startup: false,
        preserve_file_mode: false,
    })
}

struct ReadOnlySource {
    config: RuntimeConfig,
}

impl ReadOnlySource {
    // formal: core — Check the role, order and disjointness of the captured and output mounts. | filesystem_rules::snapshot_export_separate
    fn open(config: RuntimeConfig, output: &Path) -> Result<Self> {
        io::directory(output)?;
        let output_parts = path_parts(output);
        for path in [&config.home, &config.state_root, &config.checkpoint_root] {
            io::directory(path)?;
            let source_parts = path_parts(path);
            if !snapshot_export_separate(&source_parts, &output_parts)
                || !snapshot_export_mount(SnapshotExportMount::Source, io::read_only(path)?)
            {
                return Err(invalid("snapshot home and journals must be mounted read-only with separate writable export storage"));
            }
        }
        if !snapshot_export_mount(SnapshotExportMount::Output, io::read_only(output)?) {
            return Err(invalid("snapshot export output must be mounted writable"));
        }
        Ok(Self { config })
    }

    // formal: core — Compare sandbox and generation before computing and checking the exact Home identity. | filesystem_rules::snapshot_export_source
    fn verify(&self, request: &HomeSnapshotExportRequest) -> Result<()> {
        if !snapshot_export_source(
            (self.config.sandbox_id.as_bytes(), self.config.generation),
            (
                request.snapshot.home.request.sandbox_id.as_bytes(),
                request.runtime_generation,
            ),
        ) {
            return Err(invalid("snapshot export source does not match its request"));
        }
        let identity = request
            .snapshot
            .home
            .identity()
            .map_err(|_| invalid("snapshot home identity is invalid"))?;
        if !snapshot_export_home(
            self.config.home_identity.as_deref().map(str::as_bytes),
            identity.as_bytes(),
        ) {
            return Err(invalid("snapshot export source does not match its request"));
        }
        let binding = crate::persistent_home::verify(&self.config)?
            .ok_or_else(|| invalid("snapshot source has no persistent binding"))?;
        if !binding.installation_ready(crate::install_state::inspect(&self.config)?.as_ref())? {
            return Err(invalid("snapshot source has no completed installation"));
        }
        Ok(())
    }
}

// formal: core — Replay a validated receipt or capture and seal from the bound source before publishing. | filesystem_rules::snapshot_export_home
fn export(
    source: &ReadOnlySource,
    request: &HomeSnapshotExportRequest,
    output: &Path,
) -> Result<HomeSnapshotExportReceipt> {
    request
        .validate()
        .map_err(|_| invalid("snapshot export request is invalid"))?;
    source.verify(request)?;
    io::publish(&output.join("export-request.json"), request)?;
    let receipt_path = output.join("export.json");
    if let Some(receipt) = io::read::<HomeSnapshotExportReceipt>(&receipt_path)? {
        receipt
            .validate_for(request)
            .map_err(|_| invalid("retained export receipt is inconsistent"))?;
        verify_archive(output, &receipt)?;
        return Ok(receipt);
    }
    let slots = agent_slots(&source.config.home)?;
    let exclusions = crate::retained_archive_exclusions::for_retained_slots(&slots)
        .ok_or_else(|| invalid("snapshot export exclusions are invalid"))?;
    let mut conversations = Vec::new();
    for identity in &request.conversations {
        let home = source.config.agent_home(&identity.agent_id);
        if !matches!(
            crate::agent_home::observe_home_parent(&home),
            HomeParent::Directory
        ) {
            return Err(invalid("snapshot is missing an admitted agent home"));
        }
        let captured = crate::conversation::capture_named(&home, &identity.conversation_id)?;
        conversations.push(HomeSnapshotExportConversation {
            identity: identity.clone(),
            archive_sha256: captured.archive_sha256,
        });
    }
    let archive = crate::checkpoint_archive::seal(&source.config.home, output, &exclusions)?;
    source.verify(request)?;
    let receipt = HomeSnapshotExportReceipt {
        request_sha256: request
            .computed_sha256()
            .map_err(|_| invalid("snapshot export request is invalid"))?,
        checkpoint: CheckpointReceipt {
            epoch: request.snapshot.epoch,
            object_reference: archive.reference,
            sha256: archive.sha256,
            writers: WriterState::Resumed,
        },
        archive_bytes: archive
            .path
            .metadata()
            .map_err(|_| invalid("export archive is missing"))?
            .len(),
        conversations,
    };
    receipt
        .validate_for(request)
        .map_err(|_| invalid("snapshot export receipt is invalid"))?;
    io::publish(&receipt_path, &receipt)?;
    Ok(receipt)
}

// formal: core — Require exact recorded file type, size and digest before accepting a retained export. | filesystem_rules::checkpoint_capture_source
fn verify_archive(output: &Path, receipt: &HomeSnapshotExportReceipt) -> Result<()> {
    let path = output.join(&receipt.checkpoint.object_reference);
    let metadata = std::fs::symlink_metadata(&path)
        .map_err(|_| invalid("retained export archive is missing"))?;
    if !checkpoint_capture_source(
        crate::agent_home::home_entry_kind(&metadata),
        metadata.len(),
        receipt.archive_bytes,
    ) || !descriptor_file_version_matches(
        crate::checkpoint_manifest::sha256_file(&path)?.as_bytes(),
        receipt.checkpoint.sha256.as_bytes(),
    ) {
        return Err(invalid(
            "retained export archive does not match its receipt",
        ));
    }
    Ok(())
}

// formal: core — Require native directory observations and refuse a slot past the export bound. | filesystem_rules::snapshot_export_slot
fn agent_slots(home: &Path) -> Result<Vec<AgentSlot>> {
    for path in [home.join(".cma"), home.join(".cma/agents")] {
        match crate::agent_home::observe_home_parent(&path) {
            HomeParent::Missing => return Ok(Vec::new()),
            HomeParent::Directory => (),
            _ => return Err(invalid("snapshot agent parent is not a real directory")),
        }
    }
    let mut slots = Vec::new();
    for entry in std::fs::read_dir(home.join(".cma/agents"))
        .map_err(|_| invalid("snapshot agents cannot be enumerated"))?
    {
        let entry = entry.map_err(|_| invalid("snapshot agent entry is unavailable"))?;
        let id = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid("snapshot agent name is invalid"))?;
        crate::paths::safe_component(&id, "snapshot agent id")?;
        let admitted = entry.file_type().is_ok_and(|kind| {
            snapshot_export_slot(
                kind.is_dir(),
                kind.is_symlink(),
                slots.len(),
                MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
            )
        });
        if !admitted {
            return Err(invalid(
                "snapshot agent directory is invalid or exceeds its bound",
            ));
        }
        slots.push(AgentSlot::new(id));
    }
    Ok(slots)
}

#[cfg(test)]
#[path = "snapshot_export_tests.rs"]
mod tests;
