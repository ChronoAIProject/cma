use cma_runtime::admission::{
    indeterminate_journal_code, journal_failure, journal_outcome, journal_owner, journal_replay,
    journal_shape, workspace_operation, JournalKey, JournalOutcome, JournalShape, JournalStatus,
};
use cma_runtime::workspace_journal_rules::{
    workspace_journal_bytes, workspace_removal_barrier_required, workspace_removed_error,
    workspace_terminal_failure_allowed, workspace_terminal_state, WorkspaceTerminalState,
    WorkspaceTerminalStatus, WorkspaceTerminalUpdate,
};
pub(super) use cma_runtime::workspace_journal_rules::MAX_JOURNAL_BYTES;

use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::failure::{Result, RuntimeError};

#[path = "workspace_journal_inventory.rs"]
mod inventory;
#[path = "workspace_journal_io.rs"]
mod io;
#[path = "workspace_journal_validation.rs"]
mod validation;
#[cfg(test)]
pub(crate) use inventory::SweepCursor;
pub(crate) use inventory::{
    has_reclaim_authorization, reclaim_path, run_sweeper, validate_inventory,
};
pub(crate) use io::{is_absent, recover_shared_move, shared_move_lock, SharedMove};
pub(crate) use validation::{IndexedTrashEvidence, LegacyTrash};

const JOURNAL_VERSION: u32 = 1;
#[cfg(test)]
const MAX_JOURNAL_ENTRIES: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Started,
    Completed,
    Failed,
    Indeterminate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFailure {
    code: String,
    detail: String,
    retryable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    version: u32,
    sandbox_id: String,
    workspace_id: String,
    operation_id: String,
    request_sha256: String,
    kind: String,
    status: Status,
    request: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<StoredFailure>,
}

#[cfg(test)]
pub(crate) enum Begin<T> {
    New(Ticket),
    Started(Ticket),
    Completed(T),
    Failed(RuntimeError),
    Indeterminate(RuntimeError),
}

#[derive(Debug, Clone)]
pub(crate) struct Ticket {
    path: PathBuf,
    record: Record,
}

#[derive(Debug)]
pub(crate) struct Pending {
    pub kind: String,
    pub ticket: Ticket,
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn begin<T: DeserializeOwned, R: Serialize>(
    state_root: &Path,
    home: &Path,
    allow_local_git: bool,
    sandbox_id: &str,
    workspace_id: &str,
    kind: &str,
    operation_id: &str,
    request_sha256: &str,
    request: &R,
) -> Result<Begin<T>> {
    validate_identity(workspace_id, kind, operation_id, request_sha256)?;
    if kind != "remove" {
        require_present(state_root, home, allow_local_git, sandbox_id, workspace_id)?;
    }
    let request = serde_json::to_value(request).map_err(|error| {
        RuntimeError::rejected(
            "workspace_request_invalid",
            format!("encode workspace operation request: {error}"),
        )
    })?;
    let path = io::journal_path(state_root, operation_id);
    match io::read_record(&path)? {
        Some(record) => resolve_existing(
            path,
            record,
            home,
            allow_local_git,
            sandbox_id,
            workspace_id,
            kind,
            operation_id,
            request_sha256,
            &request,
        ),
        None => create_started(
            state_root,
            home,
            allow_local_git,
            sandbox_id,
            workspace_id,
            kind,
            operation_id,
            request_sha256,
            request,
        ),
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn create_started<T: DeserializeOwned>(
    state_root: &Path,
    home: &Path,
    allow_local_git: bool,
    sandbox_id: &str,
    workspace_id: &str,
    kind: &str,
    operation_id: &str,
    request_sha256: &str,
    request: serde_json::Value,
) -> Result<Begin<T>> {
    let record = Record {
        version: JOURNAL_VERSION,
        sandbox_id: sandbox_id.into(),
        workspace_id: workspace_id.into(),
        operation_id: operation_id.into(),
        request_sha256: request_sha256.into(),
        kind: kind.into(),
        status: Status::Started,
        request,
        receipt: None,
        failure: None,
    };
    validate_stored(&record, home, allow_local_git)?;
    let ticket = Ticket {
        path: io::journal_path(state_root, operation_id),
        record,
    };
    match ticket.persist_new() {
        Ok(()) => Ok(Begin::New(ticket)),
        Err(error) if error.code == "workspace_journal_raced" => {
            let record = io::read_record(&ticket.path)?
                .ok_or_else(|| corrupt("raced workspace journal disappeared"))?;
            resolve_existing(
                ticket.path,
                record,
                home,
                allow_local_git,
                sandbox_id,
                workspace_id,
                kind,
                operation_id,
                request_sha256,
                &ticket.record.request,
            )
        }
        Err(error) => Err(error),
    }
}

// formal: core — Check each retained owner and resume only the admitted records. | workspace_removal_barrier_required
pub(crate) fn started(
    state_root: &Path,
    sandbox_id: &str,
    home: &Path,
    allow_local_git: bool,
) -> Result<Vec<Pending>> {
    let files = io::scan(state_root)?;
    for file in &files {
        validate_stored(&file.record, home, allow_local_git)?;
        if !journal_owner(
            file.record.sandbox_id.as_bytes(),
            sandbox_id.as_bytes(),
            true,
        ) {
            return Err(corrupt(
                "workspace operation journal belongs to another sandbox",
            ));
        }
    }
    let records = io::reconcile(files)?;
    let mut pending = Vec::new();
    for file in records.into_iter().filter_map(|file| {
        match journal_outcome(projected_status(file.record.status), file) {
            JournalOutcome::Resume(file) => Some(file),
            _ => None,
        }
    }) {
        let ticket = Ticket {
            path: file.path,
            record: file.record,
        };
        if workspace_removal_barrier_required(ticket.record.kind.as_bytes()) {
            if let Err(error) = require_present(
                state_root,
                home,
                allow_local_git,
                sandbox_id,
                &ticket.record.workspace_id,
            ) {
                if !workspace_removed_error(error.code.as_bytes()) {
                    return Err(error);
                }
                ticket.fail(&error)?;
                continue;
            }
        }
        pending.push(Pending {
            kind: ticket.record.kind.clone(),
            ticket,
        });
    }
    Ok(pending)
}

// The removal intent is a permanent barrier, including before its I/O completes.
// formal: core — Validate the retained removal and require the checked exact replay key. | journal_replay
fn require_present(
    state_root: &Path,
    home: &Path,
    allow_local_git: bool,
    sandbox_id: &str,
    workspace_id: &str,
) -> Result<()> {
    let operation_id = format!("workspace:{workspace_id}:remove:v1");
    let Some(record) = io::read_record(&io::journal_path(state_root, &operation_id))? else {
        return Ok(());
    };
    validate_stored(&record, home, allow_local_git)?;
    if !journal_replay(
        JournalKey::Workspace(
            record.operation_id.as_bytes(),
            record.request_sha256.as_bytes(),
            record.workspace_id.as_bytes(),
            record.sandbox_id.as_bytes(),
            record.kind.as_bytes(),
        ),
        JournalKey::Workspace(
            operation_id.as_bytes(),
            record.request_sha256.as_bytes(),
            record.workspace_id.as_bytes(),
            sandbox_id.as_bytes(),
            b"remove",
        ),
        true,
    ) {
        return Err(corrupt(
            "workspace removal barrier belongs to another operation",
        ));
    }
    Err(RuntimeError::rejected(
        "workspace_removed",
        "workspace removal was admitted; preparation and setup cannot resume",
    ))
}

impl Pending {
    // formal: no decision — Decode the retained request through the selected caller's Serde type.
    pub(crate) fn request<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_value(self.ticket.record.request.clone()).map_err(|error| {
            corrupt(&format!(
                "decode pending workspace operation request: {error}"
            ))
        })
    }
}

impl Ticket {
    // formal: core — Encode the supplied completion and apply the checked terminal fields. | workspace_terminal_state
    pub(crate) fn complete<T: Serialize>(mut self, receipt: &T) -> Result<()> {
        let receipt = serde_json::to_value(receipt).map_err(|error| {
            RuntimeError::unavailable(
                "workspace_journal_io_failed",
                format!("encode workspace operation receipt: {error}"),
            )
        })?;
        self.apply_terminal(workspace_terminal_state(WorkspaceTerminalUpdate::Completion(receipt)));
        self.persist_atomic()
    }

    // formal: core — Check that a supplied failure is terminal and persist its checked fields. | workspace_terminal_failure_allowed
    pub(crate) fn fail(mut self, error: &RuntimeError) -> Result<()> {
        if !workspace_terminal_failure_allowed(error.retryable) {
            return Err(corrupt(
                "retryable workspace failure cannot become a terminal journal record",
            ));
        }
        self.apply_terminal(workspace_terminal_state(WorkspaceTerminalUpdate::Failure(failure(error))));
        self.persist_atomic()
    }

    // formal: core — Resolve the retained operation's indeterminate code and persist the checked terminal fields. | workspace_terminal_state
    pub(crate) fn indeterminate(mut self, detail: &str) -> Result<RuntimeError> {
        let code = indeterminate_code(&self.record.kind)?;
        let error = RuntimeError::rejected(code, detail);
        self.apply_terminal(workspace_terminal_state(WorkspaceTerminalUpdate::Indeterminate(failure(&error))));
        self.persist_atomic()?;
        Ok(error)
    }

    // formal: no decision — Project the checked state fields into the retained wire type.
    fn apply_terminal(&mut self, state: WorkspaceTerminalState<serde_json::Value, StoredFailure>) {
        self.record.status = match state.status {
            WorkspaceTerminalStatus::Completed => Status::Completed,
            WorkspaceTerminalStatus::Failed => Status::Failed,
            WorkspaceTerminalStatus::Indeterminate => Status::Indeterminate,
        };
        self.record.receipt = state.receipt;
        self.record.failure = state.failure;
    }

    #[cfg(test)]
    fn persist_new(&self) -> Result<()> {
        io::persist_new(&self.path, &encode_record(&self.record)?)
    }

    // formal: core — Persist the same record only after the checked encoding bound. | workspace_journal_bytes
    fn persist_atomic(&self) -> Result<()> {
        io::persist_atomic(&self.path, &encode_record(&self.record)?)
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn resolve_existing<T: DeserializeOwned>(
    path: PathBuf,
    record: Record,
    home: &Path,
    allow_local_git: bool,
    sandbox_id: &str,
    workspace_id: &str,
    kind: &str,
    operation_id: &str,
    request_sha256: &str,
    request: &serde_json::Value,
) -> Result<Begin<T>> {
    validate_stored(&record, home, allow_local_git)?;
    if !journal_replay(
        JournalKey::Workspace(
            record.operation_id.as_bytes(),
            record.request_sha256.as_bytes(),
            record.workspace_id.as_bytes(),
            record.sandbox_id.as_bytes(),
            record.kind.as_bytes(),
        ),
        JournalKey::Workspace(
            operation_id.as_bytes(),
            request_sha256.as_bytes(),
            workspace_id.as_bytes(),
            sandbox_id.as_bytes(),
            kind.as_bytes(),
        ),
        &record.request == request,
    ) {
        return Err(RuntimeError::rejected(
            "workspace_replay_mismatch",
            "workspace operation replay differs from the admitted request",
        ));
    }
    let ticket = Ticket { path, record };
    match journal_outcome(projected_status(ticket.record.status), ticket) {
        JournalOutcome::Resume(ticket) => Ok(Begin::Started(ticket)),
        JournalOutcome::ReturnReceipt(ticket) => serde_json::from_value(
            ticket
                .record
                .receipt
                .ok_or_else(|| corrupt("completed workspace operation has no receipt"))?,
        )
        .map(Begin::Completed)
        .map_err(|error| corrupt(&format!("decode workspace operation receipt: {error}"))),
        JournalOutcome::ReturnFailure(ticket) => Ok(Begin::Failed(stored_error(&ticket.record)?)),
        JournalOutcome::ReturnIndeterminate(ticket) => {
            Ok(Begin::Indeterminate(stored_error(&ticket.record)?))
        }
    }
}

// formal: core — Attach the existing refusal to the checked Workspace identity. | workspace_name::workspace_rendered_identity_allowed
fn validate_identity(
    workspace_id: &str,
    kind: &str,
    operation_id: &str,
    request_sha256: &str,
) -> Result<()> {
    if !cma_runtime::workspace_name::workspace_rendered_identity_allowed(
        workspace_id,
        kind,
        operation_id.as_bytes(),
        request_sha256.as_bytes(),
    ) {
        return Err(RuntimeError::rejected(
            "workspace_operation_invalid",
            "workspace operation identity is invalid",
        ));
    }
    Ok(())
}

// formal: blocked — Project the Serde status and presence of JSON evidence into the checked terminal shape. | journal_shape_contract
fn validate_stored(record: &Record, home: &Path, allow_local_git: bool) -> Result<()> {
    if cma_runtime::admission::journal_binding(record.version, JOURNAL_VERSION, None, None)
        .is_some()
    {
        return Err(corrupt(
            "workspace operation journal version is unsupported",
        ));
    }
    validate_identity(
        &record.workspace_id,
        &record.kind,
        &record.operation_id,
        &record.request_sha256,
    )
    .map_err(|_| corrupt("workspace journal operation identity is invalid"))?;
    validation::validate_request_and_receipt(record, home, allow_local_git)?;
    let status = projected_status(record.status);
    match journal_shape(status, record.receipt.is_some(), record.failure.is_some()) {
        JournalShape::Valid => Ok(()),
        JournalShape::MissingFailure => Err(corrupt("terminal workspace operation has no failure")),
        JournalShape::ValidateFailure => validate_failure(record.failure.as_ref(), None),
        JournalShape::ValidateIndeterminate => validate_failure(
            record.failure.as_ref(),
            Some(indeterminate_code(&record.kind)?),
        ),
        JournalShape::Invalid => Err(corrupt("workspace journal terminal shape is invalid")),
    }
}

// formal: no decision — Project each retained Serde status tag to its corresponding journal tag.
fn projected_status(status: Status) -> JournalStatus {
    match status {
        Status::Started => JournalStatus::Started,
        Status::Completed => JournalStatus::Completed,
        Status::Failed => JournalStatus::Failed,
        Status::Indeterminate => JournalStatus::Indeterminate,
    }
}

// formal: blocked — Borrow the Serde stored failure and translate the checked decision into RuntimeError. | journal_failure_contract
fn validate_failure(failure: Option<&StoredFailure>, expected_code: Option<&str>) -> Result<()> {
    let failure = failure.ok_or_else(|| corrupt("terminal workspace operation has no failure"))?;
    if !journal_failure(
        failure.code.as_bytes(),
        &failure.detail,
        failure.retryable,
        expected_code.map(str::as_bytes),
    ) {
        return Err(corrupt(
            "workspace journal failure is not a typed terminal failure",
        ));
    }
    Ok(())
}

// formal: core — Map the checked raw operation to its fixed indeterminate code. | workspace_operation
fn indeterminate_code(kind: &str) -> Result<&'static str> {
    workspace_operation(kind.as_bytes())
        .map(indeterminate_journal_code)
        .ok_or_else(|| corrupt("workspace journal contains an unknown operation kind"))
}

// formal: core — Encode the supplied record and check the actual encoded byte count. | workspace_journal_bytes
fn encode_record(record: &Record) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(record).map_err(|error| {
        RuntimeError::unavailable(
            "workspace_journal_io_failed",
            format!("encode workspace operation journal: {error}"),
        )
    })?;
    if !workspace_journal_bytes(bytes.len() as u64) {
        return Err(corrupt("workspace operation journal entry is oversized"));
    }
    Ok(bytes)
}

// formal: no decision — Copy the supplied failure fields into their retained wire representation.
fn failure(error: &RuntimeError) -> StoredFailure {
    StoredFailure {
        code: error.code.clone(),
        detail: error.detail.clone(),
        retryable: error.retryable,
    }
}

#[cfg(test)]
fn stored_error(record: &Record) -> Result<RuntimeError> {
    record
        .failure
        .as_ref()
        .map(|failure| {
            RuntimeError::recorded(
                failure.code.clone(),
                failure.detail.clone(),
                failure.retryable,
            )
        })
        .ok_or_else(|| corrupt("terminal workspace operation has no failure"))
}

// formal: no decision — Construct the fixed journal corruption error with the supplied detail.
pub(super) fn corrupt(detail: &str) -> RuntimeError {
    RuntimeError::rejected("workspace_journal_corrupt", detail)
}

// formal: no decision — Attach the supplied I/O error and operation to the fixed unavailable code.
pub(super) fn io_error(operation: &'static str, error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "workspace_journal_io_failed",
        format!("{operation}: {error}"),
    )
}

#[cfg(test)]
#[path = "workspace_journal_tests.rs"]
mod tests;
