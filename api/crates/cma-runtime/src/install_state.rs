use cma_runtime::admission::{install_input, InstallInput, InstallPhase, SetupCommand};
use cma_runtime::install_state_rules::{
    install_entry_bound, install_filename, install_initial_allowed, install_reconcile,
    install_record_matches, install_recovery, install_replacement_request, install_terminal,
    legacy_partial_decode, legacy_partial_discard, InstallFile, InstallOutcomeView,
    InstallReconcile, InstallRecordView, InstallRecovery, InstallRecoveryInput, InstallRequestView,
    STATE_FILE, TEMP_PREFIX, TEMP_SUFFIX,
};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::command::{validate_commands, CommandLimits};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install::{InheritedInstallProof, InstallCompletion, InstallIntent};
use crate::install_state_validation::{command_views, read_record, read_state_file, stage_record};
use crate::paths::path_is_directory;

pub(crate) const RECORD_VERSION: u8 = 2;
const STATE_DIRECTORY: &str = "runtime-state";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum InstallRecord {
    Started {
        version: u8,
        sandbox_id: String,
        request: InstallIntent,
    },
    Completed {
        version: u8,
        sandbox_id: String,
        request: InstallIntent,
        receipt: InstallCompletion,
    },
    Failed {
        version: u8,
        sandbox_id: String,
        request: InstallIntent,
        code: String,
        detail: String,
        retryable: bool,
    },
    Indeterminate {
        version: u8,
        sandbox_id: String,
        request: InstallIntent,
    },
    Inherited {
        version: u8,
        sandbox_id: String,
        receipt: InheritedInstallProof,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecoveryState {
    Absent,
    Completed,
    Inherited(InheritedInstallProof),
    Terminal,
}

impl InstallRecord {
    pub(crate) fn started(config: &RuntimeConfig, request: &InstallIntent) -> Self {
        Self::Started {
            version: RECORD_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            request: request.clone(),
        }
    }

    pub(crate) fn completed(
        config: &RuntimeConfig,
        request: &InstallIntent,
        receipt: InstallCompletion,
    ) -> Self {
        Self::Completed {
            version: RECORD_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            request: request.clone(),
            receipt,
        }
    }

    pub(crate) fn failed(
        config: &RuntimeConfig,
        request: &InstallIntent,
        error: &RuntimeError,
    ) -> Self {
        Self::Failed {
            version: RECORD_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            request: request.clone(),
            code: error.code.clone(),
            detail: error.detail.clone(),
            retryable: error.retryable,
        }
    }

    pub(crate) fn indeterminate(config: &RuntimeConfig, request: &InstallIntent) -> Self {
        Self::Indeterminate {
            version: RECORD_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            request: request.clone(),
        }
    }

    #[cfg(test)]
    pub(crate) fn inherited(config: &RuntimeConfig, receipt: InheritedInstallProof) -> Self {
        Self::Inherited {
            version: RECORD_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            receipt,
        }
    }

    // formal: no decision — Project the decoded installation record tag.
    pub(crate) fn phase(&self) -> InstallPhase {
        match self {
            Self::Started { .. } => InstallPhase::Started,
            Self::Completed { .. } => InstallPhase::Completed,
            Self::Failed { .. } => InstallPhase::Failed,
            Self::Indeterminate { .. } => InstallPhase::Indeterminate,
            Self::Inherited { .. } => InstallPhase::Inherited,
        }
    }

    // formal: no decision — Borrow the request field from the variants that store it.
    pub(crate) fn install_request(&self) -> Option<&InstallIntent> {
        match self {
            Self::Started { request, .. }
            | Self::Completed { request, .. }
            | Self::Failed { request, .. }
            | Self::Indeterminate { request, .. } => Some(request),
            Self::Inherited { .. } => None,
        }
    }

    // formal: no decision — Borrow the version and sandbox identity stored in each variant.
    pub(crate) fn identity(&self) -> (u8, &str) {
        match self {
            Self::Started {
                version,
                sandbox_id,
                ..
            }
            | Self::Completed {
                version,
                sandbox_id,
                ..
            }
            | Self::Failed {
                version,
                sandbox_id,
                ..
            }
            | Self::Indeterminate {
                version,
                sandbox_id,
                ..
            }
            | Self::Inherited {
                version,
                sandbox_id,
                ..
            } => (*version, sandbox_id),
        }
    }
}

pub(crate) fn validate_request(request: &InstallIntent) -> Result<()> {
    let length = request.operation_id.len();
    let blank = request.operation_id.trim().is_empty();
    let control = request.operation_id.chars().any(char::is_control);
    let header = install_input(length, blank, control, true);
    if header == InstallInput::Operation {
        return Err(RuntimeError::rejected(
            "install_operation_invalid",
            "install operation id is empty, too large, or contains control characters",
        ));
    }
    if install_input(length, blank, control, request.has_valid_sha256()) == InstallInput::Digest {
        return Err(RuntimeError::rejected(
            "install_digest_invalid",
            "install request digest does not match its execution fields",
        ));
    }
    CommandLimits::install(
        request.timeout_seconds,
        request.total_timeout_seconds,
        request.output_limit_bytes,
    )?;
    validate_commands(&request.commands)
}

// formal: blocked — Publish the indeterminate installation receipt when the recovery plan calls for it. | install_recovery
pub(crate) fn recover(config: &RuntimeConfig) -> Result<RecoveryState> {
    let record = load(config)?.map(|record| match record {
        InstallRecord::Started { request, .. } => InstallRecoveryInput::Started(request),
        InstallRecord::Completed { .. } => InstallRecoveryInput::Completed,
        InstallRecord::Inherited { receipt, .. } => InstallRecoveryInput::Inherited(receipt),
        InstallRecord::Failed { .. } | InstallRecord::Indeterminate { .. } => {
            InstallRecoveryInput::Terminal
        }
    });
    match install_recovery(record) {
        InstallRecovery::Absent => Ok(RecoveryState::Absent),
        InstallRecovery::MarkIndeterminate(request) => {
            replace(config, &InstallRecord::indeterminate(config, &request))?;
            Ok(RecoveryState::Terminal)
        }
        InstallRecovery::Completed => Ok(RecoveryState::Completed),
        InstallRecovery::Inherited(receipt) => Ok(RecoveryState::Inherited(receipt)),
        InstallRecovery::Terminal => Ok(RecoveryState::Terminal),
    }
}

pub(crate) fn load(config: &RuntimeConfig) -> Result<Option<InstallRecord>> {
    let Some(files) = scan(config, true)? else {
        return Ok(None);
    };
    for file in &files {
        crate::install_state_validation::validate_record(config, &file.record)?;
    }
    reconcile(config, files)
}

/// Inspect published installation authority without recovering journals or running work.
pub(crate) fn inspect(config: &RuntimeConfig) -> Result<Option<InstallRecord>> {
    let Some(files) = scan(config, false)? else {
        return Ok(None);
    };
    let mut canonical = None;
    for file in files {
        crate::install_state_validation::validate_record(config, &file.record)?;
        if file.kind == InstallFile::Canonical {
            canonical = Some(file.record);
        } else {
            return Err(RuntimeError::unavailable(
                "install_state_recovery_pending",
                "installation state publication requires journal recovery",
            ));
        }
    }
    Ok(canonical)
}

// formal: blocked — Publish the decoded Started record through a filesystem hard link. | install_initial_allowed
pub(crate) fn write_initial(config: &RuntimeConfig, record: &InstallRecord) -> Result<bool> {
    crate::install_state_validation::validate_record(config, record)?;
    if !install_initial_allowed(record.phase()) {
        return Err(invalid("initial installation state is not admissible"));
    }
    let directory = ensure_state_directory(config)?;
    let writing = stage_record(config, record)?;
    let published = match crate::fs_durability::hard_link(&writing, &directory.join(STATE_FILE)) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) => return Err(state_io("publish installation intent", error)),
    };
    remove_temporary(&writing)?;
    Ok(published)
}

// formal: blocked — Filesystem publication uses the terminal phase and full decoded receipt comparison. | install_record_matches
pub(crate) fn replace(config: &RuntimeConfig, record: &InstallRecord) -> Result<()> {
    crate::install_state_validation::validate_record(config, record)?;
    if !install_terminal(record.phase()) {
        return Err(invalid("replacement installation state is not terminal"));
    }
    let directory = ensure_state_directory(config)?;
    let operation = record
        .install_request()
        .ok_or_else(|| invalid("historical installation authority cannot be replaced"))?;
    let temporary = replacement_path(&directory, operation);
    let writing = stage_record(config, record)?;
    match crate::fs_durability::hard_link(&writing, &temporary) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if !records_match(&read_record(&temporary)?, record) {
                return Err(invalid(
                    "staged installation outcome names a different receipt",
                ));
            }
            crate::fs_durability::sync_parent(&temporary)
                .map_err(|error| state_io("sync staged installation outcome", error))?;
        }
        Err(error) => return Err(state_io("prepare installation state replacement", error)),
    }
    crate::fs_durability::rename(&temporary, &directory.join(STATE_FILE))
        .map_err(|error| state_io("publish installation state", error))?;
    remove_temporary(&writing)
}

struct StateFile {
    path: PathBuf,
    kind: InstallFile,
    record: InstallRecord,
}

// formal: blocked — Iterate filesystem entries and decode JSON around checked journal names, bounds and legacy partial cleanup. | legacy_partial_discard
fn scan(config: &RuntimeConfig, recover_legacy_partial: bool) -> Result<Option<Vec<StateFile>>> {
    let directory = state_directory(config);
    match std::fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(state_io("inspect installation state directory", error)),
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => return Err(invalid("installation state path is not a real directory")),
    }
    let mut files = Vec::new();
    let entries = std::fs::read_dir(&directory)
        .map_err(|error| state_io("list installation state directory", error))?;
    for (count, entry) in entries.enumerate() {
        if !install_entry_bound(count) {
            return Err(invalid("installation state directory has too many entries"));
        }
        let entry = entry.map_err(|error| state_io("read installation state entry", error))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid("installation state filename is not UTF-8"))?;
        if name == crate::ledger_format::BARRIER {
            crate::ledger_format::installation_marker(config)?;
            continue;
        }
        if name == crate::retirement_format::BARRIER {
            crate::retirement_format::installation_marker(config)?;
            continue;
        }
        let kind = classify(&name)?;
        let path = entry.path();
        let bytes = read_state_file(&path)?;
        let record = match serde_json::from_slice(&bytes) {
            Ok(record) => record,
            Err(error) if legacy_partial_decode(recover_legacy_partial, kind, error.is_eof()) => {
                let canonical = read_record(&directory.join(STATE_FILE))?;
                crate::install_state_validation::validate_record(config, &canonical)?;
                if let InstallRecord::Started { ref request, .. } = canonical {
                    let intended = replacement_filename(request);
                    if legacy_partial_discard(
                        canonical.phase(),
                        name.as_bytes(),
                        intended.as_bytes(),
                    ) {
                        // The former writer could interrupt this named write.
                        // The Started record still prevents replay.
                        remove_temporary(&path)?;
                        continue;
                    }
                }
                return Err(invalid(error.to_string()));
            }
            Err(error) => return Err(invalid(error.to_string())),
        };
        files.push(StateFile { path, kind, record });
    }
    Ok(Some(files))
}

// formal: blocked — Retain, recover or remove journal files through filesystem effects around checked request and record comparisons. | install_reconcile
fn reconcile(config: &RuntimeConfig, files: Vec<StateFile>) -> Result<Option<InstallRecord>> {
    let mut canonical = None;
    let mut temporary = Vec::new();
    for file in files {
        match file.kind {
            InstallFile::Canonical if canonical.is_none() => canonical = Some(file),
            InstallFile::Canonical => return Err(invalid("installation state is duplicated")),
            InstallFile::Temporary => temporary.push(file),
        }
    }
    let Some(mut canonical) = canonical else {
        return if temporary.is_empty() {
            Ok(None)
        } else {
            Err(invalid(
                "installation state replacement has no canonical record",
            ))
        };
    };
    if temporary.is_empty() {
        return Ok(Some(canonical.record));
    }
    if temporary.iter().any(|candidate| {
        !install_replacement_request(
            canonical.record.install_request().map(request_view),
            candidate.record.install_request().map(request_view),
            candidate.record.phase(),
        )
    }) {
        return Err(invalid(
            "installation state replacement does not follow its canonical record",
        ));
    }
    let replacement = temporary.pop().expect("temporary state is non-empty");
    if temporary
        .iter()
        .any(|candidate| !records_match(&candidate.record, &replacement.record))
    {
        return Err(invalid(
            "installation state has conflicting durable replacements",
        ));
    }
    let action = install_reconcile(
        record_view(&canonical.record, &record_commands(&canonical.record)),
        record_view(&replacement.record, &record_commands(&replacement.record)),
    );
    match action {
        InstallReconcile::Promote => {
            crate::fs_durability::rename(&replacement.path, &state_path(config))
                .map_err(|error| state_io("recover installation state replacement", error))?;
            canonical.record = replacement.record;
        }
        InstallReconcile::DiscardDuplicate => remove_temporary(&replacement.path)?,
        InstallReconcile::Conflict => {
            return Err(invalid(
                "terminal installation state conflicts with a replacement",
            ));
        }
    }
    for stale in temporary {
        remove_temporary(&stale.path)?;
    }
    Ok(Some(canonical.record))
}

fn ensure_state_directory(config: &RuntimeConfig) -> Result<PathBuf> {
    crate::fs_durability::create_dir_all(&config.checkpoint_root)
        .map_err(|error| state_io("create installation state root", error))?;
    let directory = state_directory(config);
    crate::fs_durability::create_dir_all(&directory)
        .map_err(|error| state_io("create installation state directory", error))?;
    if !path_is_directory(&directory) {
        return Err(invalid(
            "installation state directory is not a real directory",
        ));
    }
    Ok(directory)
}

// formal: core — Convert the filename bytes and map the checked classification to the existing error. | install_filename
fn classify(name: &str) -> Result<InstallFile> {
    install_filename(name.as_bytes())
        .ok_or_else(|| invalid("installation state directory contains an unknown file"))
}

// formal: blocked — Apply filesystem removal and map its I/O error. | fs_durability::remove_file
fn remove_temporary(path: &Path) -> Result<()> {
    crate::fs_durability::remove_file(path)
        .map_err(|error| state_io("remove recovered installation state", error))
}

fn state_directory(config: &RuntimeConfig) -> PathBuf {
    config.checkpoint_root.join(STATE_DIRECTORY)
}

fn state_path(config: &RuntimeConfig) -> PathBuf {
    state_directory(config).join(STATE_FILE)
}

fn replacement_path(directory: &Path, request: &InstallIntent) -> PathBuf {
    directory.join(replacement_filename(request))
}

// formal: blocked — Render the SHA-256 library digest of the operation ID as the retained filename. | replacement_path
fn replacement_filename(request: &InstallIntent) -> String {
    let key = Sha256::digest(request.operation_id.as_bytes());
    format!("{TEMP_PREFIX}{key:x}{TEMP_SUFFIX}")
}

// formal: no decision — Construct the fixed invalid installation error with its supplied detail.
fn invalid(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::rejected("install_state_invalid", detail)
}

pub(crate) fn state_io(operation: &'static str, error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("install_state_unavailable", format!("{operation}: {error}"))
}

// formal: core — Project the checked filename classification for inspection callers. | install_filename
pub(crate) fn inspection_temporary_name(name: &str) -> Result<bool> {
    classify(name).map(|kind| kind == InstallFile::Temporary)
}

// formal: no decision — Borrow the exact execution fields stored in the decoded intent.
fn request_view(request: &InstallIntent) -> InstallRequestView<'_> {
    InstallRequestView {
        operation: request.operation_id.as_bytes(),
        digest: request.request_sha256.as_bytes(),
        commands: &request.commands,
        timeout: request.timeout_seconds,
        total_timeout: request.total_timeout_seconds,
        output_limit: request.output_limit_bytes,
    }
}

// formal: no decision — Project the completed receipt's command fields in their stored order.
fn record_commands(record: &InstallRecord) -> Vec<SetupCommand<'_>> {
    let InstallRecord::Completed { receipt, .. } = record else {
        return Vec::new();
    };
    command_views(receipt)
}

// formal: no decision — Map the decoded record and its command projections to the checked view.
fn record_view<'a>(
    record: &'a InstallRecord,
    commands: &'a [SetupCommand<'a>],
) -> InstallRecordView<'a> {
    let (version, sandbox) = record.identity();
    let outcome = match record {
        InstallRecord::Started { .. } => InstallOutcomeView::Started,
        InstallRecord::Completed { receipt, .. } => InstallOutcomeView::Completed {
            operation: receipt.operation_id.as_bytes(),
            digest: receipt.request_sha256.as_bytes(),
            commands,
        },
        InstallRecord::Failed {
            code,
            detail,
            retryable,
            ..
        } => InstallOutcomeView::Failed {
            code: code.as_bytes(),
            detail: detail.as_bytes(),
            retryable: *retryable,
        },
        InstallRecord::Indeterminate { .. } => InstallOutcomeView::Indeterminate,
        InstallRecord::Inherited { receipt, .. } => InstallOutcomeView::Inherited {
            operation: receipt.operation_id.as_bytes(),
            digest: receipt.request_sha256.as_bytes(),
            restore_digest: receipt.restore_request_sha256.as_bytes(),
            installation_inherited: receipt.installation_inherited,
        },
    };
    InstallRecordView {
        version,
        sandbox: sandbox.as_bytes(),
        request: record.install_request().map(request_view),
        outcome,
    }
}

// formal: core — Compare both decoded records and their ordered command projections. | install_record_matches
fn records_match(left: &InstallRecord, right: &InstallRecord) -> bool {
    install_record_matches(
        record_view(left, &record_commands(left)),
        record_view(right, &record_commands(right)),
    )
}

#[cfg(test)]
mod publication_tests {
    use super::*;

    #[test]
    fn terminal_record_never_discards_a_different_replacement() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let config = RuntimeConfig::for_test(root.join("home"));
        let request = InstallIntent::new("install-custody", Vec::new());
        let failure = |detail| {
            InstallRecord::failed(
                &config,
                &request,
                &RuntimeError::rejected("command_failed", detail),
            )
        };
        let directory = config.checkpoint_root.join("runtime-state");
        std::fs::create_dir_all(&directory).unwrap();
        let canonical = directory.join("install-v2.json");
        let temporary = directory.join(".install-custody.tmp");
        let before = serde_json::to_vec(&failure("original")).unwrap();
        let conflict = serde_json::to_vec(&failure("different")).unwrap();
        std::fs::write(&canonical, &before).unwrap();
        std::fs::write(&temporary, &conflict).unwrap();

        let error = load(&config).unwrap_err();
        assert_eq!(error.code, "install_state_invalid");
        assert_eq!(
            error.detail,
            "terminal installation state conflicts with a replacement"
        );
        assert_eq!(std::fs::read(&canonical).unwrap(), before);
        assert_eq!(std::fs::read(&temporary).unwrap(), conflict);

        std::fs::write(&temporary, &before).unwrap();
        assert_eq!(load(&config).unwrap(), Some(failure("original")));
        assert_eq!(std::fs::read(&canonical).unwrap(), before);
        assert!(!temporary.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
