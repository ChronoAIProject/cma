use cma_runtime::admission::{install_input, InstallInput, InstallPhase};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::command::{validate_commands, CommandLimits};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install::{InheritedInstallProof, InstallCompletion, InstallIntent};
use crate::install_state_validation::{read_record, read_state_file, stage_record};
use crate::paths::path_is_directory;

pub(crate) const RECORD_VERSION: u8 = 2;
const STATE_DIRECTORY: &str = "runtime-state";
const STATE_FILE: &str = "install-v2.json";
const MAX_STATE_ENTRIES: usize = 32;
const TEMP_PREFIX: &str = ".install-";
const TEMP_SUFFIX: &str = ".tmp";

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

    pub(crate) fn phase(&self) -> InstallPhase {
        match self {
            Self::Started { .. } => InstallPhase::Started,
            Self::Completed { .. } => InstallPhase::Completed,
            Self::Failed { .. } => InstallPhase::Failed,
            Self::Indeterminate { .. } => InstallPhase::Indeterminate,
            Self::Inherited { .. } => InstallPhase::Inherited,
        }
    }

    pub(crate) fn install_request(&self) -> Option<&InstallIntent> {
        match self {
            Self::Started { request, .. }
            | Self::Completed { request, .. }
            | Self::Failed { request, .. }
            | Self::Indeterminate { request, .. } => Some(request),
            Self::Inherited { .. } => None,
        }
    }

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

    fn terminal(&self) -> bool {
        !matches!(self, Self::Started { .. })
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

pub(crate) fn recover(config: &RuntimeConfig) -> Result<RecoveryState> {
    let Some(record) = load(config)? else {
        return Ok(RecoveryState::Absent);
    };
    match record {
        InstallRecord::Started { ref request, .. } => {
            replace(config, &InstallRecord::indeterminate(config, request))?;
            Ok(RecoveryState::Terminal)
        }
        InstallRecord::Completed { .. } => Ok(RecoveryState::Completed),
        InstallRecord::Inherited { receipt, .. } => Ok(RecoveryState::Inherited(receipt)),
        InstallRecord::Failed { .. } | InstallRecord::Indeterminate { .. } => {
            Ok(RecoveryState::Terminal)
        }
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
        if file.kind == FileKind::Canonical {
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

pub(crate) fn write_initial(config: &RuntimeConfig, record: &InstallRecord) -> Result<bool> {
    crate::install_state_validation::validate_record(config, record)?;
    if !matches!(record, InstallRecord::Started { .. }) {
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

pub(crate) fn replace(config: &RuntimeConfig, record: &InstallRecord) -> Result<()> {
    crate::install_state_validation::validate_record(config, record)?;
    if !record.terminal() {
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
            if &read_record(&temporary)? != record {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Canonical,
    Temporary,
}

struct StateFile {
    path: PathBuf,
    kind: FileKind,
    record: InstallRecord,
}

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
        if count == MAX_STATE_ENTRIES {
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
            Err(error)
                if recover_legacy_partial && kind == FileKind::Temporary && error.is_eof() =>
            {
                let canonical = read_record(&directory.join(STATE_FILE))?;
                crate::install_state_validation::validate_record(config, &canonical)?;
                match canonical {
                    InstallRecord::Started { request, .. }
                        if path == replacement_path(&directory, &request) =>
                    {
                        // The former writer could interrupt this named write.
                        // The Started record still prevents replay.
                        remove_temporary(&path)?;
                        continue;
                    }
                    _ => return Err(invalid(error.to_string())),
                }
            }
            Err(error) => return Err(invalid(error.to_string())),
        };
        files.push(StateFile { path, kind, record });
    }
    Ok(Some(files))
}

fn reconcile(config: &RuntimeConfig, files: Vec<StateFile>) -> Result<Option<InstallRecord>> {
    let mut canonical = None;
    let mut temporary = Vec::new();
    for file in files {
        match file.kind {
            FileKind::Canonical if canonical.is_none() => canonical = Some(file),
            FileKind::Canonical => return Err(invalid("installation state is duplicated")),
            FileKind::Temporary => temporary.push(file),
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
        !candidate.record.terminal()
            || canonical.record.install_request().is_none()
            || candidate.record.install_request() != canonical.record.install_request()
    }) {
        return Err(invalid(
            "installation state replacement does not follow its canonical record",
        ));
    }
    let replacement = temporary.pop().expect("temporary state is non-empty");
    if temporary
        .iter()
        .any(|candidate| candidate.record != replacement.record)
    {
        return Err(invalid(
            "installation state has conflicting durable replacements",
        ));
    }
    if matches!(canonical.record, InstallRecord::Started { .. }) {
        crate::fs_durability::rename(&replacement.path, &state_path(config))
            .map_err(|error| state_io("recover installation state replacement", error))?;
        canonical.record = replacement.record;
    } else if canonical.record != replacement.record {
        return Err(invalid(
            "terminal installation state conflicts with a replacement",
        ));
    } else {
        remove_temporary(&replacement.path)?;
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

fn classify(name: &str) -> Result<FileKind> {
    if name == STATE_FILE {
        return Ok(FileKind::Canonical);
    }
    if name.starts_with(TEMP_PREFIX)
        && name.ends_with(TEMP_SUFFIX)
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    {
        return Ok(FileKind::Temporary);
    }
    Err(invalid(
        "installation state directory contains an unknown file",
    ))
}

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
    let key = Sha256::digest(request.operation_id.as_bytes());
    directory.join(format!("{TEMP_PREFIX}{key:x}{TEMP_SUFFIX}"))
}

fn invalid(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::rejected("install_state_invalid", detail)
}

pub(crate) fn state_io(operation: &'static str, error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("install_state_unavailable", format!("{operation}: {error}"))
}

pub(crate) fn inspection_temporary_name(name: &str) -> Result<bool> {
    classify(name).map(|kind| kind == FileKind::Temporary)
}
