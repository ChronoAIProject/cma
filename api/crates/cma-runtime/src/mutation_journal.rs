use cma_runtime::admission::{
    indeterminate_journal_code, journal_failure, journal_shape, JournalShape, JournalStatus,
};

use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::path::PathBuf;

#[cfg(test)]
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use cma_runtime::journal_recovery::{journal_close, journal_extent, living_open};
use cma_runtime::mutation_subject::mutation_subject_operation;

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};

#[path = "mutation_journal_codec.rs"]
mod codec;

#[path = "mutation_journal_io.rs"]
mod io;
#[cfg(test)]
#[path = "mutation_journal_lookup.rs"]
mod lookup;
#[path = "mutation_operation.rs"]
mod operation;
#[path = "mutation_process_history.rs"]
pub(crate) mod process_history;
#[path = "mutation_journal_validation.rs"]
mod validation;
pub(crate) use operation::{ActiveAgent, Operation, Subject};
#[cfg(test)]
pub(crate) use validation::{HistoricalAgentHome, HistoricalAgentOpen, HistoricalAgentRemoval};

const JOURNAL_VERSION: u32 = 1;
pub(super) const MAX_JOURNAL_BYTES: u64 = 1024 * 1024;
pub(super) const MAX_JOURNAL_ENTRIES: usize = 1_024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime_generation: Option<u64>,
    operation_id: String,
    request_sha256: String,
    payload_sha256: String,
    subject: Subject,
    status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    receipt: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<StoredFailure>,
}

impl Record {
    // formal: no decision — Borrow stored fields with the journal state number.
    fn replay_view(&self) -> cma_runtime::mutation_receipt::RecordView<'_> {
        cma_runtime::mutation_receipt::RecordView {
            version: self.version,
            sandbox_id: &self.sandbox_id,
            runtime_generation: self.runtime_generation,
            operation_id: &self.operation_id,
            request_sha256: &self.request_sha256,
            payload_sha256: &self.payload_sha256,
            status: cma_runtime::mutation_receipt::journal_state(projected_status(self.status)),
            failure: self
                .failure
                .as_ref()
                .map(|f| (f.code.as_str(), f.detail.as_str(), f.retryable)),
        }
    }

    // formal: core — Compare the wire request and JSON exactly, including the complete Skill payload. | mutation_receipt::same_record
    pub(crate) fn matches_terminal(&self, next: &Self) -> bool {
        use cma_runtime::mutation_subject::same_ordinary_mutation_subject;
        cma_runtime::mutation_receipt::same_record(self.replay_view(), next.replay_view())
            && self.receipt == next.receipt
            && match (&self.subject, &next.subject) {
                (
                    Subject::InstallAgentSkill { request: a },
                    Subject::InstallAgentSkill { request: b },
                ) => a == b,
                _ => {
                    same_ordinary_mutation_subject(self.subject.observed(), next.subject.observed())
                }
            }
    }

    pub(crate) fn operation(&self) -> Operation {
        Operation {
            operation_id: self.operation_id.clone(),
            request_sha256: self.request_sha256.clone(),
            payload_sha256: self.payload_sha256.clone(),
            subject: self.subject.clone(),
        }
    }
}

#[derive(Debug)]
#[cfg(test)]
pub(crate) enum Begin<T> {
    New(Ticket),
    Started(Ticket),
    Completed(T),
    Failed(RuntimeError),
    Indeterminate(RuntimeError),
}

#[derive(Debug, Clone)]
#[cfg(test)]
pub(crate) struct Ticket {
    path: PathBuf,
    record: Record,
}

#[cfg(test)]
pub(crate) fn admitted(config: &RuntimeConfig, operation: &Operation) -> Result<bool> {
    Ok(read_exact(config, operation)?.is_some())
}

#[cfg(test)]
pub(crate) fn find_proof_record(
    config: &RuntimeConfig,
    operation_id: &str,
    scope_subject: &Subject,
) -> Result<Option<Record>> {
    lookup::find_for_proof(config, operation_id, scope_subject)
}

#[cfg(test)]
fn read_exact(config: &RuntimeConfig, operation: &Operation) -> Result<Option<Record>> {
    validation::validate_operation(operation, config)?;
    let Some(record) = lookup::find(config, operation)? else {
        return Ok(None);
    };
    ensure_exact(&record, operation)?;
    Ok(Some(record))
}

pub(crate) fn validate_operation(config: &RuntimeConfig, operation: &Operation) -> Result<()> {
    validation::validate_operation(operation, config)
}

#[cfg(test)]
pub(crate) fn begin<T: DeserializeOwned>(
    config: &RuntimeConfig,
    operation: &Operation,
) -> Result<Begin<T>> {
    validation::validate_operation(operation, config)?;
    let path = io::journal_path(
        &crate::mutation_scope::root(config, &operation.subject),
        &operation.operation_id,
    );
    if let Some(record) = lookup::find(config, operation)? {
        return resolve_existing(path, record, operation);
    }
    crate::mutation_capacity::check(config, std::slice::from_ref(operation))?;
    create_started(config, operation)
}

#[cfg(test)]
fn create_started<T: DeserializeOwned>(
    config: &RuntimeConfig,
    operation: &Operation,
) -> Result<Begin<T>> {
    let record = Record {
        version: JOURNAL_VERSION,
        sandbox_id: config.sandbox_id.clone(),
        runtime_generation: crate::mutation_scope::generation(config, &operation.subject),
        operation_id: operation.operation_id.clone(),
        request_sha256: operation.request_sha256.clone(),
        payload_sha256: operation.payload_sha256.clone(),
        subject: operation.subject.clone(),
        status: Status::Started,
        receipt: None,
        failure: None,
    };
    validation::validate_record(&record, config)?;
    let ticket = Ticket {
        path: io::journal_path(
            &crate::mutation_scope::root(config, &operation.subject),
            &operation.operation_id,
        ),
        record,
    };
    match ticket.persist_new() {
        Ok(()) => Ok(Begin::New(ticket)),
        Err(error) if error.code == "mutation_journal_raced" => begin(config, operation),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
pub(crate) fn started(config: &RuntimeConfig) -> Result<Vec<Operation>> {
    Ok(records(config)?
        .into_iter()
        .filter(|record| record.status == Status::Started)
        .map(|record| record.operation())
        .collect())
}

#[cfg(test)]
pub(crate) fn validate_all(config: &RuntimeConfig) -> Result<()> {
    records(config).map(|_| ())
}

pub(crate) fn active_agents(config: &RuntimeConfig) -> Result<Vec<ActiveAgent>> {
    use cma_runtime_wire::agent_process_identity::AgentProcessAction::{Close, Open};

    let records = read_records(config, io::ReadMode::PublishedProcesses)?;
    let closed = records
        .iter()
        .filter(|record| {
            journal_close(
                mutation_subject_operation(record.subject.observed()),
                projected_status(record.status),
            )
        })
        .map(|record| record.operation_id.clone())
        .collect::<BTreeSet<_>>();
    let mut active = BTreeMap::new();
    for record in records {
        let Subject::OpenAgent {
            agent_id,
            cwd,
            home,
        } = record.subject
        else {
            continue;
        };
        let incarnation = Open
            .incarnation(&agent_id, &record.operation_id)
            .ok_or_else(|| corrupt("runtime journal contains an invalid process identity"))?;
        if living_open(
            projected_status(record.status),
            closed.contains(&Close.operation_id(&agent_id, incarnation)),
        )
            && active
                .insert(
                    agent_id.clone(),
                    ActiveAgent {
                        agent_id,
                        cwd,
                        home,
                    },
                )
                .is_some()
        {
            return Err(corrupt(
                "runtime journal contains multiple active process incarnations",
            ));
        }
    }
    Ok(active.into_values().collect())
}

#[cfg(test)]
impl Ticket {
    pub(crate) fn complete<T: Serialize>(mut self, receipt: &T) -> Result<()> {
        self.record.status = Status::Completed;
        self.record.receipt = Some(serde_json::to_value(receipt).map_err(|error| {
            RuntimeError::unavailable(
                "mutation_journal_io_failed",
                format!("encode runtime mutation receipt: {error}"),
            )
        })?);
        self.record.failure = None;
        self.persist_atomic()
    }

    pub(crate) fn fail(mut self, error: &RuntimeError) -> Result<()> {
        if error.retryable {
            return Err(corrupt(
                "retryable runtime mutation failure cannot become terminal",
            ));
        }
        self.record.status = Status::Failed;
        self.record.receipt = None;
        self.record.failure = Some(stored_failure(error));
        self.persist_atomic()
    }

    pub(crate) fn indeterminate(mut self, detail: &str) -> Result<RuntimeError> {
        let error = RuntimeError::rejected(indeterminate_code(&self.record.subject), detail);
        self.record.status = Status::Indeterminate;
        self.record.receipt = None;
        self.record.failure = Some(stored_failure(&error));
        self.persist_atomic()?;
        Ok(error)
    }

    fn persist_new(&self) -> Result<()> {
        io::persist_new(&self.path, &encode_record(&self.record)?)
    }

    fn persist_atomic(&self) -> Result<()> {
        io::persist_atomic(&self.path, &encode_record(&self.record)?)
    }
}

#[cfg(test)]
pub(crate) fn inventory(config: &RuntimeConfig) -> Result<Vec<Operation>> {
    read_records(config, io::ReadMode::Inventory)
        .map(|records| records.iter().map(Record::operation).collect())
}

#[cfg(test)]
fn records(config: &RuntimeConfig) -> Result<Vec<Record>> {
    crate::mutation_capacity::check_recovery(config)?;
    read_records(config, io::ReadMode::Recover)
}

fn read_records(config: &RuntimeConfig, mode: io::ReadMode) -> Result<Vec<Record>> {
    let mut files = Vec::new();
    let mut budget = crate::mutation_recovery::ScanBudget::new(MAX_JOURNAL_ENTRIES);
    for root in crate::mutation_scope::roots(config)? {
        files.extend(io::scan(&root, &mut budget)?);
    }
    for file in &files {
        validation::validate_record(&file.record, config)?;
        if !cma_runtime::admission::journal_owner(
            file.record.sandbox_id.as_bytes(),
            config.sandbox_id.as_bytes(),
            true,
        ) {
            return Err(corrupt(
                "runtime mutation journal belongs to another sandbox",
            ));
        }
        if file.path.parent()
            != io::journal_path(
                &crate::mutation_scope::root(config, &file.record.subject),
                &file.record.operation_id,
            )
            .parent()
        {
            return Err(corrupt(
                "runtime mutation journal is in another generation scope",
            ));
        }
    }
    let records: Vec<_> = io::reconcile(files, mode)?
        .into_iter()
        .map(|file| file.record)
        .collect();
    process_history::validate_records(&records)?;
    Ok(records)
}

#[cfg(test)]
fn resolve_existing<T: DeserializeOwned>(
    path: PathBuf,
    record: Record,
    operation: &Operation,
) -> Result<Begin<T>> {
    use cma_runtime::admission::{journal_outcome, JournalOutcome};

    ensure_exact(&record, operation)?;
    let ticket = Ticket { path, record };
    match journal_outcome(projected_status(ticket.record.status), ticket) {
        JournalOutcome::Resume(ticket) => Ok(Begin::Started(ticket)),
        JournalOutcome::ReturnReceipt(ticket) => serde_json::from_value(
            ticket
                .record
                .receipt
                .ok_or_else(|| corrupt("completed runtime mutation has no receipt"))?,
        )
        .map(Begin::Completed)
        .map_err(|error| corrupt(&format!("decode runtime mutation receipt: {error}"))),
        JournalOutcome::ReturnFailure(ticket) => Ok(Begin::Failed(stored_error(&ticket.record)?)),
        JournalOutcome::ReturnIndeterminate(ticket) => {
            Ok(Begin::Indeterminate(stored_error(&ticket.record)?))
        }
    }
}

fn ensure_exact(record: &Record, operation: &Operation) -> Result<()> {
    if record.operation() != *operation {
        return Err(RuntimeError::rejected(
            "runtime_mutation_replay_mismatch",
            "runtime mutation replay differs from the admitted request or rendered payload",
        ));
    }
    Ok(())
}

// formal: blocked — Borrow the native Serde Status tag for the checked receipt and failure rule. | journal_shape_contract
pub(super) fn projected_status(status: Status) -> JournalStatus {
    match status {
        Status::Started => JournalStatus::Started,
        Status::Completed => JournalStatus::Completed,
        Status::Failed => JournalStatus::Failed,
        Status::Indeterminate => JournalStatus::Indeterminate,
    }
}

// formal: blocked — Borrow the Serde stored failure and translate the checked decision into RuntimeError. | journal_failure_contract
fn validate_failure(failure: Option<&StoredFailure>, expected_code: Option<&str>) -> Result<()> {
    let failure = failure.ok_or_else(|| corrupt("terminal runtime mutation has no failure"))?;
    if !journal_failure(
        failure.code.as_bytes(),
        &failure.detail,
        failure.retryable,
        expected_code.map(str::as_bytes),
    ) {
        return Err(corrupt(
            "runtime mutation journal failure is not a typed terminal failure",
        ));
    }
    Ok(())
}

// formal: blocked — Project the Serde status and presence of JSON evidence into the checked terminal shape. | journal_shape_contract
pub(super) fn validate_terminal_shape(record: &Record) -> Result<()> {
    let status = projected_status(record.status);
    match journal_shape(status, record.receipt.is_some(), record.failure.is_some()) {
        JournalShape::Valid => Ok(()),
        JournalShape::MissingFailure => Err(corrupt("terminal runtime mutation has no failure")),
        JournalShape::ValidateFailure => validate_failure(record.failure.as_ref(), None),
        JournalShape::ValidateIndeterminate => validate_failure(
            record.failure.as_ref(),
            Some(indeterminate_code(&record.subject)),
        ),
        JournalShape::Invalid => Err(corrupt(
            "runtime mutation journal terminal shape is invalid",
        )),
    }
}

// formal: core — Use the checked subject category to render the existing unknown-outcome code. | mutation_subject::mutation_subject_operation
fn indeterminate_code(subject: &Subject) -> &'static str {
    indeterminate_journal_code(cma_runtime::mutation_subject::mutation_subject_operation(
        subject.observed(),
    ))
}

// formal: core — Serialize the retained journal and enforce the complete byte bound. | journal_recovery::journal_extent
fn encode_record(record: &Record) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(record).map_err(|error| {
        RuntimeError::unavailable(
            "mutation_journal_io_failed",
            format!("encode runtime mutation journal: {error}"),
        )
    })?;
    if !journal_extent(bytes.len() as u64) {
        return Err(corrupt("runtime mutation journal entry is oversized"));
    }
    Ok(bytes)
}

#[cfg(test)]
fn stored_failure(error: &RuntimeError) -> StoredFailure {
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
        .ok_or_else(|| corrupt("terminal runtime mutation has no failure"))
}

pub(super) fn corrupt(detail: &str) -> RuntimeError {
    RuntimeError::rejected("mutation_journal_corrupt", detail)
}

pub(super) fn io_error(operation: &'static str, error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable(
        "mutation_journal_io_failed",
        format!("{operation}: {error}"),
    )
}

#[cfg(test)]
#[path = "mutation_journal_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mutation_capacity_tests.rs"]
pub(crate) mod capacity_tests;

#[cfg(test)]
#[test]
fn journal_indeterminate_codes_follow_the_stored_subject() {
    let open = Subject::OpenAgent {
        agent_id: "agent-1".into(),
        cwd: "/workspace/one".into(),
        home: "/agents/one".into(),
    };
    let close = Subject::CloseAgent {
        agent_id: "agent-1".into(),
    };
    let other = Subject::RemoveAgentHome {
        agent_id: "agent-1".into(),
    };
    assert_eq!(indeterminate_code(&open), "agent_open_outcome_unknown");
    assert_eq!(indeterminate_code(&close), "agent_close_outcome_unknown");
    assert_eq!(
        indeterminate_code(&other),
        "runtime_mutation_outcome_unknown"
    );
}
