//! Offline archive export. No supervisor, Agent, credential or network service starts.

use crate::config::RuntimeConfig;
use crate::failure::Result;
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
use cma_runtime_wire::home_snapshot_export::{
    HomeSnapshotExportConversation, HomeSnapshotExportReceipt, RuntimeSnapshotExportInput,
    SnapshotExportInputError, MAX_SNAPSHOT_EXPORT_CONVERSATIONS,
};
use layer3_adapter::decode_snapshot_export_input;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "snapshot_export_io.rs"]
mod io;
use io::invalid;

pub(crate) async fn run(arguments: &[std::ffi::OsString]) -> Result<()> {
    if arguments.len() != 2 {
        return Err(invalid(
            "snapshot export requires a request file and an existing output directory",
        ));
    }
    let request_path = PathBuf::from(&arguments[0]);
    let output = PathBuf::from(&arguments[1]);
    let record = io::read_projected(&request_path)?
        .ok_or_else(|| invalid("snapshot export request is missing"))?;
    let request = decode_request(&record)?;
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

// formal: blocked — Map provider decoding and validation failures to the existing snapshot export errors. | Serde and native Home authority | The provider codec validates the request before returning the neutral projection. | snapshot_export::tests::export_uses_one_fixed_tree_and_the_admitted_conversation
fn decode_request(record: &[u8]) -> Result<RuntimeSnapshotExportInput> {
    decode_snapshot_export_input(record).map_err(|error| match error {
        SnapshotExportInputError::MalformedRecord => invalid("export record is malformed"),
        SnapshotExportInputError::InvalidRequest => invalid("snapshot export request is invalid"),
        SnapshotExportInputError::InvalidHomeIdentity => {
            invalid("snapshot home identity is invalid")
        }
        SnapshotExportInputError::UnencodableRecord => invalid("export record cannot be encoded"),
    })
}

fn source_config(request: &RuntimeSnapshotExportInput) -> Result<RuntimeConfig> {
    let sandbox_id = &request.sandbox_id;
    crate::paths::safe_component(sandbox_id, "snapshot sandbox id")?;
    Ok(RuntimeConfig {
        bind: "127.0.0.1:0".parse().expect("literal loopback address"),
        sandbox_id: sandbox_id.clone(),
        generation: request.runtime_generation,
        home_identity: Some(request.home_identity.clone()),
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
    fn open(config: RuntimeConfig, output: &Path) -> Result<Self> {
        io::directory(output)?;
        for path in [&config.home, &config.state_root, &config.checkpoint_root] {
            io::directory(path)?;
            if output.starts_with(path) || path.starts_with(output) || !io::read_only(path)? {
                return Err(invalid("snapshot home and journals must be mounted read-only with separate writable export storage"));
            }
        }
        if io::read_only(output)? {
            return Err(invalid("snapshot export output must be mounted writable"));
        }
        Ok(Self { config })
    }

    fn verify(&self, request: &RuntimeSnapshotExportInput) -> Result<()> {
        if self.config.sandbox_id != request.sandbox_id
            || self.config.generation != request.runtime_generation
            || self.config.home_identity.as_deref() != Some(request.home_identity.as_str())
        {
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

fn export(
    source: &ReadOnlySource,
    request: &RuntimeSnapshotExportInput,
    output: &Path,
) -> Result<HomeSnapshotExportReceipt> {
    source.verify(request)?;
    io::publish_export_request(&output.join("export-request.json"), &request.request_record)?;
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
        if !crate::paths::path_is_directory(&home) {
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
        request_sha256: request.request_sha256.clone(),
        checkpoint: CheckpointReceipt {
            epoch: request.snapshot_epoch,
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

fn verify_archive(output: &Path, receipt: &HomeSnapshotExportReceipt) -> Result<()> {
    let path = output.join(&receipt.checkpoint.object_reference);
    let metadata = std::fs::symlink_metadata(&path)
        .map_err(|_| invalid("retained export archive is missing"))?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() != receipt.archive_bytes
        || crate::checkpoint_manifest::sha256_file(&path)? != receipt.checkpoint.sha256
    {
        return Err(invalid(
            "retained export archive does not match its receipt",
        ));
    }
    Ok(())
}

fn agent_slots(home: &Path) -> Result<Vec<AgentSlot>> {
    for path in [home.join(".cma"), home.join(".cma/agents")] {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => (),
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
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
            || slots.len() >= MAX_SNAPSHOT_EXPORT_CONVERSATIONS
        {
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
