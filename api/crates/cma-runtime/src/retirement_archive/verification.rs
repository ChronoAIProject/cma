//! Verify one committed group without loading its byte history into memory.
use cma_runtime::enforcement::exact_bytes;
use cma_runtime::ledger_archive_rules::{
    archive_group_totals, archive_next_row, archive_payload_bytes, archive_row_owner,
};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::{group_key, invalid, storage_error, GroupProof, Receipt, SourceRecord};
use crate::config::RuntimeConfig;
use crate::failure::Result;

// formal: core — Route the supplied group and receipt through the checked record visitor. | ledger_archive_rules::archive_group_totals
pub(super) fn group(
    db: &Connection,
    config: &RuntimeConfig,
    proof: &GroupProof,
    receipt: &Receipt,
) -> Result<()> {
    visit(db, config, proof, receipt, |_| Ok(()))
}

// formal: core — Admit each row within the expected budget and verify the complete retained group. | ledger_archive_rules::archive_group_totals
pub(super) fn visit(
    db: &Connection,
    config: &RuntimeConfig,
    proof: &GroupProof,
    receipt: &Receipt,
    mut consume: impl FnMut(&SourceRecord) -> Result<()>,
) -> Result<()> {
    let mut statement = db.prepare(
        "SELECT scope,kind,source_name,sha256,payload FROM archived_records WHERE group_key=? ORDER BY scope,kind,source_name",
    ).map_err(|_| storage_error())?;
    let mut rows = statement.query([&proof.key]).map_err(|_| storage_error())?;
    let mut digest = Sha256::new();
    let mut records = 0_u64;
    let mut bytes = 0_u64;
    while let Some(row) = rows.next().map_err(|_| storage_error())? {
        let next_count = archive_next_row(records, receipt.records).ok_or_else(invalid)?;
        let scope: Vec<u8> = row.get(0).map_err(|_| invalid())?;
        let record = SourceRecord {
            scope: u64::from_be_bytes(scope.try_into().map_err(|_| invalid())?),
            kind: row.get(1).map_err(|_| invalid())?,
            name: row.get(2).map_err(|_| invalid())?,
            bytes: row.get(4).map_err(|_| invalid())?,
        };
        let expected: String = row.get(3).map_err(|_| invalid())?;
        let observed_payload = format!("{:x}", Sha256::digest(&record.bytes));
        if !exact_bytes(observed_payload.as_bytes(), expected.as_bytes()) {
            return Err(invalid());
        }
        let operation = record.operation(config)?;
        if !exact_bytes(group_key(&operation).as_bytes(), proof.key.as_bytes()) {
            return Err(invalid());
        }
        let owner: Option<String> = db
            .query_row(
                "SELECT group_key FROM retired_operations WHERE scope=? AND operation_id=?",
                params![
                    record.scope.to_be_bytes().as_slice(),
                    operation.operation_id
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| storage_error())?;
        if !archive_row_owner(owner.as_deref().map(str::as_bytes), proof.key.as_bytes()) {
            return Err(invalid());
        }
        consume(&record)?;
        record.hash_into(&mut digest);
        records = next_count;
        bytes = archive_payload_bytes(bytes, record.bytes.len() as u64).ok_or_else(invalid)?;
    }
    if !archive_group_totals((records, bytes), (receipt.records, receipt.bytes)) {
        return Err(invalid());
    }
    let observed_source = format!("{:x}", digest.finalize());
    if !exact_bytes(observed_source.as_bytes(), proof.source_sha256.as_bytes()) {
        return Err(invalid());
    }
    Ok(())
}
