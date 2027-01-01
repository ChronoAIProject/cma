use cma_runtime::admission::JournalStatus;
use cma_runtime::mutation_receipt::{self as receipt, Outcome, ReplayCheck};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{
    budget, conflict_cleanup_evidence::PreBindingRefusalFence, invalid, processes, storage_error,
};
use crate::config::RuntimeConfig;
use crate::failure::Result;
use crate::mutation_journal::{Operation, Record, Status};

pub(crate) struct Entry {
    pub(crate) record: Record,
    #[cfg(test)]
    pub(crate) new: bool,
}

pub(super) fn scope(config: &RuntimeConfig, operation: &Operation) -> [u8; 8] {
    crate::mutation_scope::generation(config, &operation.subject)
        .unwrap_or(0)
        .to_be_bytes()
}

// formal: core — Read before insertion and bound the encoded identity before reserving a scope row. | mutation_receipt::fits_column
pub(super) fn reserve(
    db: &Connection,
    config: &RuntimeConfig,
    operation: &Operation,
) -> Result<bool> {
    if load(db, config, operation)?.is_some() {
        return Ok(false);
    }
    let identity = serde_json::to_vec(operation).map_err(|_| invalid())?;
    if !receipt::fits_column(receipt::Encoded::Identity, identity.len()) {
        return Err(invalid());
    }
    let scope = scope(config, operation);
    let normal = budget::reserve(db, &scope, operation)?;
    db.execute(
        "INSERT INTO operations VALUES (?,?,?,0,?,NULL)",
        params![scope.as_slice(), operation.operation_id, identity, normal],
    )
    .map_err(|_| storage_error())?;
    Ok(normal)
}

pub(super) struct Stored {
    pub(super) record: Option<Record>,
    normal: bool,
}

// formal: core — Decode the bounded Serde identity and require the exact ID and scope before loading its record. | mutation_receipt::indexed_operation_key
pub(super) fn load_id(
    db: &Connection,
    config: &RuntimeConfig,
    generation_scope: &[u8; 8],
    operation_id: &str,
) -> Result<Option<Record>> {
    let identity: Option<Vec<u8>> = db
        .query_row(
            "SELECT identity FROM operations WHERE scope=? AND operation_id=? AND status>0",
            params![generation_scope.as_slice(), operation_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| storage_error())?;
    let Some(identity) = identity else {
        return Ok(None);
    };
    if !receipt::fits_column(receipt::Encoded::Identity, identity.len()) {
        return Err(invalid());
    }
    let operation: Operation = serde_json::from_slice(&identity).map_err(|_| invalid())?;
    if !receipt::indexed_operation_key(
        &operation.operation_id,
        operation_id,
        u64::from_be_bytes(scope(config, &operation)),
        u64::from_be_bytes(*generation_scope),
    ) {
        return Err(invalid());
    }
    let record = load(db, config, &operation)?.and_then(|stored| stored.record);
    Ok(Some(record.ok_or_else(invalid)?))
}

// formal: core — Decode the admitted operation and its record, check domain identity and compare the exact SQLite status. | mutation_receipt::stored_status
pub(super) fn load(
    db: &Connection,
    config: &RuntimeConfig,
    operation: &Operation,
) -> Result<Option<Stored>> {
    type Row = (Vec<u8>, i64, bool, Option<Vec<u8>>);
    let row: Option<Row> = db
        .query_row(
            "SELECT identity,status,normal,record FROM operations WHERE scope=? AND operation_id=?",
            params![scope(config, operation).as_slice(), operation.operation_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|_| storage_error())?;
    let Some((identity, status, normal, bytes)) = row else {
        return Ok(None);
    };
    if !receipt::fits_column(receipt::Encoded::Identity, identity.len()) {
        return Err(invalid());
    }
    let stored: Operation = serde_json::from_slice(&identity).map_err(|_| invalid())?;
    if stored != *operation {
        return Err(crate::failure::RuntimeError::rejected(
            "runtime_mutation_replay_mismatch",
            "runtime mutation replay differs from the admitted request or rendered payload",
        ));
    }
    let record = bytes.map(|b| Record::decode(&b, config)).transpose()?;
    if let Some(record) = &record {
        record.exact(operation)?;
    }
    if !receipt::stored_status(
        status,
        record.as_ref().map(|record| status_number(record.status())),
    ) {
        return Err(invalid());
    }
    Ok(Some(Stored { record, normal }))
}

pub(super) fn begin(
    db: &Connection,
    config: &RuntimeConfig,
    operation: &Operation,
) -> Result<Entry> {
    let stored = load(db, config, operation)?.ok_or_else(invalid)?;
    if let Some(record) = stored.record {
        return Ok(Entry {
            record,
            #[cfg(test)]
            new: false,
        });
    }
    let record = Record::started(config, operation)?;
    db.execute(
        "UPDATE operations SET status=1,record=? WHERE scope=? AND operation_id=? AND status=0",
        params![
            record.encode()?,
            scope(config, operation).as_slice(),
            operation.operation_id
        ],
    )
    .map_err(|_| storage_error())?;
    processes::update(db, config, &record)?;
    Ok(Entry {
        record,
        #[cfg(test)]
        new: true,
    })
}

// formal: core — Validate the typed record, compare terminal fields and wire payloads or write status and process accounting in the transaction. | mutation_receipt::started_receipt
pub(super) fn finish(db: &Connection, config: &RuntimeConfig, record: &Record) -> Result<()> {
    record.validate(config)?;
    let incoming = status_number(record.status());
    if receipt::started_receipt(incoming) {
        return Err(invalid());
    }
    let operation = record.operation();
    let stored = load(db, config, &operation)?.ok_or_else(invalid)?;
    let prior = stored.record.ok_or_else(invalid)?;
    if !receipt::started_receipt(status_number(prior.status())) {
        return if prior.matches_terminal(record) {
            Ok(())
        } else {
            Err(invalid())
        };
    }
    let scope = scope(config, &operation);
    db.execute(
        "UPDATE operations SET status=?,record=? WHERE scope=? AND operation_id=? AND status=1",
        params![
            incoming,
            record.encode()?,
            scope.as_slice(),
            operation.operation_id
        ],
    )
    .map_err(|_| storage_error())?;
    processes::update(db, config, record)?;
    budget::finish(db, &scope, stored.normal)
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MutationOutcome {
    Completed {
        receipt: serde_json::Value,
    },
    Failed {
        code: String,
        detail: String,
    },
    PreBindingRefused {
        code: String,
        detail: String,
        provenance: Box<PreBindingRefusalFence>,
    },
    Indeterminate {
        code: String,
        detail: String,
    },
}

impl MutationOutcome {
    // formal: no decision — Borrow the exact variant and error fields, keeping JSON and provenance in the owner.
    fn view(&self) -> Outcome<'_> {
        match self {
            Self::Completed { .. } => Outcome::Completed,
            Self::Failed { code, detail } => Outcome::Failed(code, detail),
            Self::PreBindingRefused { code, detail, .. } => {
                Outcome::PreBindingRefused(code, detail)
            }
            Self::Indeterminate { code, detail } => Outcome::Indeterminate(code, detail),
        }
    }

    // formal: core — Project the Serde variant and obtain the durable receipt state. | mutation_receipt::outcome_state
    pub(super) fn state(&self) -> i64 {
        receipt::outcome_state(self.view())
    }

    // formal: core — Compare opaque JSON receipts or retained provenance only for the selected replay case. | mutation_receipt::finish_check
    pub(super) fn matches_finish(&self, next: &Self) -> bool {
        match receipt::finish_check(self.view(), next.view()) {
            ReplayCheck::Accept => true,
            ReplayCheck::Reject => false,
            ReplayCheck::CompareReceipt => matches!((self, next),
                (Self::Completed { receipt: a }, Self::Completed { receipt: b }) if a == b),
            ReplayCheck::CompareProvenance => matches!((self, next),
                (Self::PreBindingRefused { provenance: a, .. }, Self::PreBindingRefused { provenance: b, .. })
                    if receipt::same_fence(a.view(), b.view())),
        }
    }

    pub(crate) fn into_result_parts(
        self,
    ) -> std::result::Result<serde_json::Value, (String, String)> {
        match self {
            Self::Completed { receipt } => Ok(receipt),
            Self::Failed { code, detail }
            | Self::PreBindingRefused { code, detail, .. }
            | Self::Indeterminate { code, detail } => Err((code, detail)),
        }
    }

    // formal: core — Use the JSON object tag, validate code and scalar count before provenance and bound the serialized envelope. | mutation_receipt::failure_fields
    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        match self {
            Self::Completed { receipt } if !receipt.is_object() => return Err(invalid()),
            Self::Failed { code, detail }
            | Self::PreBindingRefused { code, detail, .. }
            | Self::Indeterminate { code, detail }
                if !receipt::failure_fields(code.as_bytes(), detail.chars().count()) =>
            {
                return Err(invalid());
            }
            _ => {}
        }
        if let Self::PreBindingRefused { provenance, .. } = self {
            provenance.validate()?;
        }
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        if !receipt::fits_column(receipt::Encoded::Outcome, bytes.len()) {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

// formal: core — Use the journal tag to encode the exact operations column. | mutation_receipt::journal_state
fn status_number(status: Status) -> i64 {
    receipt::journal_state(match status {
        Status::Started => JournalStatus::Started,
        Status::Completed => JournalStatus::Completed,
        Status::Failed => JournalStatus::Failed,
        Status::Indeterminate => JournalStatus::Indeterminate,
    })
}

pub(super) fn evict_terminals(db: &Connection, scope: &str) -> Result<usize> {
    db.execute(
        "DELETE FROM mutation_receipts WHERE scope=?1 AND terminal_rank <= (
            SELECT terminal_rank FROM mutation_receipts
            WHERE scope=?1 AND terminal_rank IS NOT NULL
            ORDER BY terminal_rank DESC LIMIT 1 OFFSET ?2
        )",
        params![scope, super::ring::RECEIPTS_PER_SCOPE],
    )
    .map_err(|_| super::storage_error())
}
