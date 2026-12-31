use cma_runtime::admission::{InstallPhase, SetupCommand};
use cma_runtime::install_replay_plan::{
    initial_install_publication, install_directory_allowed, install_inspection, install_journal_layout,
    install_operation_id_allowed, install_partial_request, install_scan_file, installation_replay,
    replacement_install_publication, stale_install_entry,
    InitialInstallPublication, InstallInspection, InstallJournalLayout, InstallLink, InstallScanFile,
    InstallationReplay, ReplacementInstallPublication,
};
use cma_runtime::install_state_rules::{
    install_entry_bound, install_filename, install_initial_allowed, install_record_matches,
    install_recovery, install_terminal,
    legacy_partial_decode, legacy_partial_discard, InstallFile, InstallOutcomeView,
    InstallRecordView, InstallRecovery, InstallRecoveryInput, InstallRequestView,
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
    // formal: no decision — Copy the request and Sandbox into the fixed Started record.
    pub(crate) fn started(config: &RuntimeConfig, request: &InstallIntent) -> Self {
        Self::Started {
            version: RECORD_VERSION,
            sandbox_id: config.sandbox_id.clone(),
            request: request.clone(),
        }
    }

    // formal: no decision — Copy the request and Sandbox and retain the supplied completion.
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

    // formal: no decision — Copy the request, Sandbox and observed failure into the fixed Failed record.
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

    // formal: no decision — Copy the request and Sandbox into the fixed Indeterminate record.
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

// formal: core — Check the retained operation ID, request digest, command limits and commands in that refusal order. | install_operation_id_allowed
pub(crate) fn validate_request(request: &InstallIntent) -> Result<()> {
    if !install_operation_id_allowed(&request.operation_id) {
        return Err(RuntimeError::rejected(
            "install_operation_invalid",
            "install operation id is empty, too large, or contains control characters",
        ));
    }
    if !request.has_valid_sha256() {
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

// formal: core — Apply the checked recovery plan to the observed installation record. | install_recovery
pub(crate) fn recover(config: &RuntimeConfig) -> Result<RecoveryState> {
    let record = load(config)?.map(|record| match record {
        InstallRecord::Started { request, .. } => InstallRecoveryInput::Started(request),
        InstallRecord::Completed { .. } => InstallRecoveryInput::Completed,
        InstallRecord::Inherited { receipt, .. } => InstallRecoveryInput::Inherited(receipt),
        InstallRecord::Failed { .. } => InstallRecoveryInput::Failed,
        InstallRecord::Indeterminate { .. } => InstallRecoveryInput::Indeterminate,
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

// formal: core — Validate the scan before applying the checked installation reconciliation. | installation_replay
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
// formal: core — Validate the observed files and expose authority only for the checked published variant. | install_inspection
pub(crate) fn inspect(config: &RuntimeConfig) -> Result<Option<InstallRecord>> {
    let Some(files) = scan(config, false)? else {
        return Ok(None);
    };
    let mut canonical = None;
    for file in files {
        crate::install_state_validation::validate_record(config, &file.record)?;
        match install_inspection(file.kind, file.record) {
            InstallInspection::Published(record) => canonical = Some(record),
            InstallInspection::RecoveryPending => {
                return Err(RuntimeError::unavailable(
                    "install_state_recovery_pending",
                    "installation state publication requires journal recovery",
                ));
            }
        }
    }
    Ok(canonical)
}

// formal: core — Publish the checked Started intent and handle the observed link outcome. | initial_install_publication
pub(crate) fn write_initial(config: &RuntimeConfig, record: &InstallRecord) -> Result<bool> {
    crate::install_state_validation::validate_record(config, record)?;
    if !install_initial_allowed(record.phase()) {
        return Err(invalid("initial installation state is not admissible"));
    }
    let directory = ensure_state_directory(config)?;
    let writing = stage_record(config, record)?;
    let link = observe_install_link(&writing, &directory.join(STATE_FILE));
    match initial_install_publication(link) {
        InitialInstallPublication::RemoveStage { published } => {
            remove_temporary(&writing)?;
            Ok(published)
        }
        InitialInstallPublication::Report(error) => {
            Err(state_io("publish installation intent", error))
        }
    }
}

// formal: core — Check replacement authority and apply the observed link disposition. | replacement_install_publication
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
    match replacement_install_publication(observe_install_link(&writing, &temporary)) {
        ReplacementInstallPublication::Rename => {}
        ReplacementInstallPublication::VerifyRetainedStage => {
            if !records_match(&read_record(&temporary)?, record) {
                return Err(invalid(
                    "staged installation outcome names a different receipt",
                ));
            }
            crate::fs_durability::sync_parent(&temporary)
                .map_err(|error| state_io("sync staged installation outcome", error))?;
        }
        ReplacementInstallPublication::Report(error) => {
            return Err(state_io("prepare installation state replacement", error));
        }
    }
    crate::fs_durability::rename(&temporary, &directory.join(STATE_FILE))
        .map_err(|error| state_io("publish installation state", error))?;
    remove_temporary(&writing)
}

// formal: no decision — Project the filesystem result and native AlreadyExists tag.
fn observe_install_link(source: &Path, target: &Path) -> InstallLink<std::io::Error> {
    match crate::fs_durability::hard_link(source, target) {
        Ok(()) => InstallLink::Created,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => InstallLink::Occupied,
        Err(error) => InstallLink::Failed(error),
    }
}

struct StateFile {
    path: PathBuf,
    kind: InstallFile,
    record: InstallRecord,
}

// formal: core — Read the directory in its native order and apply checked filename and partial-write dispositions. | install_scan_file
fn scan(config: &RuntimeConfig, recover_legacy_partial: bool) -> Result<Option<Vec<StateFile>>> {
    let directory = state_directory(config);
    match std::fs::symlink_metadata(&directory) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(state_io("inspect installation state directory", error)),
        Ok(metadata)
            if install_directory_allowed(Some((metadata.is_dir(), metadata.file_type().is_symlink()))) =>
        {}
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
        let kind = match install_scan_file(
            name.as_bytes(),
            crate::ledger_format::BARRIER.as_bytes(),
            crate::retirement_format::BARRIER.as_bytes(),
        ) {
            InstallScanFile::LedgerMarker => {
                crate::ledger_format::installation_marker(config)?;
                continue;
            }
            InstallScanFile::RetirementMarker => {
                crate::retirement_format::installation_marker(config)?;
                continue;
            }
            InstallScanFile::State(kind) => kind,
            InstallScanFile::Unknown => {
                return Err(invalid("installation state directory contains an unknown file"));
            }
        };
        let path = entry.path();
        let bytes = read_state_file(&path)?;
        let record = match serde_json::from_slice(&bytes) {
            Ok(record) => record,
            Err(error) if legacy_partial_decode(recover_legacy_partial, kind, error.is_eof()) => {
                let canonical = read_record(&directory.join(STATE_FILE))?;
                crate::install_state_validation::validate_record(config, &canonical)?;
                let observed = match &canonical {
                    InstallRecord::Started { request, .. } => InstallRecoveryInput::Started(request),
                    InstallRecord::Completed { .. } => InstallRecoveryInput::Completed,
                    InstallRecord::Failed { .. } => InstallRecoveryInput::Failed,
                    InstallRecord::Indeterminate { .. } => InstallRecoveryInput::Indeterminate,
                    InstallRecord::Inherited { receipt, .. } => InstallRecoveryInput::Inherited(receipt),
                };
                if let Some(request) = install_partial_request(observed) {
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

// formal: core — Build the checked replacement plan from the decoded scan and apply its ordered filesystem effects. | installation_replay
fn reconcile(config: &RuntimeConfig, files: Vec<StateFile>) -> Result<Option<InstallRecord>> {
    let kinds: Vec<_> = files.iter().map(|file| file.kind).collect();
    let (canonical, latest) = match install_journal_layout(&kinds) {
        InstallJournalLayout::DuplicateCanonical => {
            return Err(invalid("installation state is duplicated"));
        }
        InstallJournalLayout::MissingCanonical => {
            return Err(invalid(
                "installation state replacement has no canonical record",
            ));
        }
        InstallJournalLayout::Empty => return Ok(None),
        InstallJournalLayout::Canonical(index) => {
            return Ok(files.into_iter().nth(index).map(|file| file.record));
        }
        InstallJournalLayout::Replacement { canonical, latest } => (canonical, latest),
    };
    let commands: Vec<_> = files
        .iter()
        .map(|file| record_commands(&file.record))
        .collect();
    let records: Vec<_> = files
        .iter()
        .zip(&commands)
        .map(|(file, commands)| record_view(&file.record, commands))
        .collect();
    let kept = match installation_replay(&records, canonical, latest) {
        InstallationReplay::MismatchedRequest => {
            return Err(invalid(
                "installation state replacement does not follow its canonical record",
            ));
        }
        InstallationReplay::ConflictingReplacements => {
            return Err(invalid(
                "installation state has conflicting durable replacements",
            ));
        }
        InstallationReplay::ConflictingCanonical => {
            return Err(invalid(
                "terminal installation state conflicts with a replacement",
            ));
        }
        InstallationReplay::Promote { from, keep } => {
            crate::fs_durability::rename(&files[from].path, &state_path(config))
                .map_err(|error| state_io("recover installation state replacement", error))?;
            keep
        }
        InstallationReplay::DiscardDuplicate { remove, keep } => {
            remove_temporary(&files[remove].path)?;
            keep
        }
    };
    for (index, file) in files.iter().enumerate() {
        if stale_install_entry(index, canonical, latest) {
            remove_temporary(&file.path)?;
        }
    }
    Ok(files.into_iter().nth(kept).map(|file| file.record))
}

// formal: core — Create the state directories and accept the published directory through the checked file type. | install_directory_allowed
fn ensure_state_directory(config: &RuntimeConfig) -> Result<PathBuf> {
    crate::fs_durability::create_dir_all(&config.checkpoint_root)
        .map_err(|error| state_io("create installation state root", error))?;
    let directory = state_directory(config);
    crate::fs_durability::create_dir_all(&directory)
        .map_err(|error| state_io("create installation state directory", error))?;
    let observed = std::fs::symlink_metadata(&directory)
        .ok()
        .map(|metadata| (metadata.is_dir(), metadata.file_type().is_symlink()));
    if !install_directory_allowed(observed) {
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

// formal: no decision — Remove the supplied journal path and attach the fixed I/O error context.
fn remove_temporary(path: &Path) -> Result<()> {
    crate::fs_durability::remove_file(path)
        .map_err(|error| state_io("remove recovered installation state", error))
}

// formal: no decision — Join the supplied checkpoint root to the journal directory.
fn state_directory(config: &RuntimeConfig) -> PathBuf {
    config.checkpoint_root.join(STATE_DIRECTORY)
}

// formal: no decision — Join the journal directory to the fixed canonical filename.
fn state_path(config: &RuntimeConfig) -> PathBuf {
    state_directory(config).join(STATE_FILE)
}

// formal: no decision — Join the retained replacement filename to the supplied directory.
fn replacement_path(directory: &Path, request: &InstallIntent) -> PathBuf {
    directory.join(replacement_filename(request))
}

// formal: no decision — Format the library digest of the supplied operation ID as the retained filename.
fn replacement_filename(request: &InstallIntent) -> String {
    let key = Sha256::digest(request.operation_id.as_bytes());
    format!("{TEMP_PREFIX}{key:x}{TEMP_SUFFIX}")
}

// formal: no decision — Construct the fixed invalid installation error with its supplied detail.
fn invalid(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::rejected("install_state_invalid", detail)
}

// formal: no decision — Preserve the fixed unavailable code and attach the supplied I/O context.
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

#[cfg(test)]
#[test]
fn installation_request_reports_the_first_refusal_in_validation_order() {
    use cma_runtime_wire::wire::v4::CommandPlan;

    let bad_plan = CommandPlan {
        commands: vec![String::new()],
        timeout_seconds: 0,
        total_timeout_seconds: 60,
        output_limit_bytes: 1024,
    };
    let mut request = InstallIntent::from_plan("\u{2002}", bad_plan.clone());
    request.request_sha256.clear();
    assert_eq!(validate_request(&request).unwrap_err().code, "install_operation_invalid");
    request.operation_id = "install".into();
    assert_eq!(validate_request(&request).unwrap_err().code, "install_digest_invalid");
    let request = InstallIntent::from_plan("install", bad_plan);
    assert_eq!(validate_request(&request).unwrap_err().code, "invalid_timeout");
    let request = InstallIntent::new("install", vec![String::new()]);
    assert_eq!(validate_request(&request).unwrap_err().code, "invalid_command");
}
