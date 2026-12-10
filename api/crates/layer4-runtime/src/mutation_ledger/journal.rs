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

pub(super) fn reserve(
    db: &Connection,
    config: &RuntimeConfig,
    operation: &Operation,
) -> Result<bool> {
    if load(db, config, operation)?.is_some() {
        return Ok(false);
    }
    let identity = serde_json::to_vec(operation).map_err(|_| invalid())?;
    if identity.len() > 65536 {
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
    if identity.len() > 65536 {
        return Err(invalid());
    }
    let operation: Operation = serde_json::from_slice(&identity).map_err(|_| invalid())?;
    if operation.operation_id != operation_id || scope(config, &operation) != *generation_scope {
        return Err(invalid());
    }
    let record = load(db, config, &operation)?.and_then(|stored| stored.record);
    Ok(Some(record.ok_or_else(invalid)?))
}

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
    if identity.len() > 65536 {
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
        if status != status_number(record.status()) {
            return Err(invalid());
        }
    } else if status != 0 {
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

pub(super) fn finish(db: &Connection, config: &RuntimeConfig, record: &Record) -> Result<()> {
    record.validate(config)?;
    if record.status() == Status::Started {
        return Err(invalid());
    }
    let operation = record.operation();
    let stored = load(db, config, &operation)?.ok_or_else(invalid)?;
    let prior = stored.record.ok_or_else(invalid)?;
    if prior.status() != Status::Started {
        return if prior == *record {
            Ok(())
        } else {
            Err(invalid())
        };
    }
    let scope = scope(config, &operation);
    db.execute(
        "UPDATE operations SET status=?,record=? WHERE scope=? AND operation_id=? AND status=1",
        params![
            status_number(record.status()),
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
    pub(super) fn state(&self) -> i64 {
        match self {
            Self::Completed { .. } => 2,
            Self::Failed { .. } | Self::PreBindingRefused { .. } => 3,
            Self::Indeterminate { .. } => 4,
        }
    }

    pub(super) fn matches_finish(&self, next: &Self) -> bool {
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (
                Self::PreBindingRefused {
                    code: prior_code,
                    detail: prior_detail,
                    ..
                },
                Self::Failed { code, detail },
            ) if prior_code == code && prior_detail == detail
        )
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

    pub(super) fn encode(&self) -> Result<Vec<u8>> {
        match self {
            Self::Completed { receipt } if !receipt.is_object() => return Err(invalid()),
            Self::Failed { code, detail }
            | Self::PreBindingRefused { code, detail, .. }
            | Self::Indeterminate { code, detail }
                if code.is_empty()
                    || code.len() > 128
                    || detail.chars().count() > 1_024
                    || !code
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') =>
            {
                return Err(invalid());
            }
            _ => {}
        }
        if let Self::PreBindingRefused { provenance, .. } = self {
            provenance.validate()?;
        }
        let bytes = serde_json::to_vec(self).map_err(|_| invalid())?;
        if bytes.len() > 1024 * 1024 {
            return Err(invalid());
        }
        Ok(bytes)
    }
}

fn status_number(status: Status) -> i64 {
    match status {
        Status::Started => 1,
        Status::Completed => 2,
        Status::Failed => 3,
        Status::Indeterminate => 4,
    }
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
