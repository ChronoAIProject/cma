//! Single-collection command authorization audit storage.
use std::future::Future;

use cma_kit_mongo::record_bson;
use futures_util::TryStreamExt;
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{CommandAuthorizationAudit, CommandLedgerError};
use layer2_core::sandbox::store::{Page, PageRequest, MAX_PAGE_SIZE};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};

use crate::command_reconcile_heads::bson_integer;

mod rules;

#[cfg(verus_keep_ghost)]
include!("command_authorization_audit/client_exports_spec.rs");

// formal: open — BSON serialization and retained Layer 2 CommandAuthorizationAudit::validate precede a fixed record projection. | audit_row_round_trips_and_refuses_mismatched_envelope
pub fn document(
    audit: &CommandAuthorizationAudit,
    schema_version: i64,
) -> Result<Document, CommandLedgerError> {
    audit.validate()?;
    Ok(doc! {
        "_id": &audit.id,
        "document_schema_version": schema_version,
        "command_id": audit.command_id.as_str(),
        "record": record_bson(audit).map_err(|_| CommandLedgerError::Corrupt)?,
    })
}

// formal: core — Decode and validate the audit, then check all outer identity fields. | command_authorization_audit::rules::audit_envelope_matches
pub fn read(
    value: &Document,
    schema_version: i64,
) -> Result<CommandAuthorizationAudit, CommandLedgerError> {
    if !rules::audit_schema_is_current(
        bson_integer(value.get("document_schema_version")),
        schema_version,
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    let stored = value
        .get("record")
        .cloned()
        .ok_or(CommandLedgerError::Corrupt)?;
    let audit =
        mongodb::bson::deserialize_from_bson(stored).map_err(|_| CommandLedgerError::Corrupt)?;
    let expected = document(&audit, schema_version)?;
    if !rules::audit_envelope_matches(
        value.get_str("_id").ok(),
        expected
            .get_str("_id")
            .map_err(|_| CommandLedgerError::Corrupt)?,
        value.get_str("command_id").ok(),
        expected
            .get_str("command_id")
            .map_err(|_| CommandLedgerError::Corrupt)?,
        value.get_i64("document_schema_version").ok(),
        schema_version,
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(audit)
}

#[derive(Debug)]
pub enum AuditAppendError {
    Invalid(CommandLedgerError),
    Driver(mongodb::error::Error),
}

// formal: open — The audit validator and MongoDB insert_one run before the caller commits its session. | admission_audit_is_atomic_immutable_and_recovered_across_replicas
pub async fn append(
    collection: &Collection<Document>,
    audit: &CommandAuthorizationAudit,
    schema_version: i64,
    session: &mut ClientSession,
) -> Result<(), AuditAppendError> {
    let row = document(audit, schema_version).map_err(AuditAppendError::Invalid)?;
    collection
        .insert_one(row)
        .session(session)
        .await
        .map_err(AuditAppendError::Driver)?;
    Ok(())
}

// formal: core — Gate the MongoDB query and use the checked boundary after decoding the returned rows. | command_authorization_audit::rules::audit_query_limit
pub async fn page(
    collection: &Collection<Document>,
    command_id: &AgentCommandId,
    page: &PageRequest,
    schema_version: i64,
) -> Result<Page<CommandAuthorizationAudit>, CommandLedgerError> {
    read_page(
        command_id,
        page,
        schema_version,
        |filter, limit| async move {
            collection
                .find(filter)
                .sort(doc! { "_id": 1 })
                .limit(limit)
                .await?
                .try_collect()
                .await
        },
    )
    .await
}

// formal: core — Check the page before issuing the MongoDB find and decode only after its result. | command_authorization_audit::rules::audit_query_limit
async fn read_page<F: Future<Output = Result<Vec<Document>, mongodb::error::Error>>>(
    command_id: &AgentCommandId,
    page: &PageRequest,
    schema_version: i64,
    find: impl FnOnce(Document, i64) -> F,
) -> Result<Page<CommandAuthorizationAudit>, CommandLedgerError> {
    let query_limit =
        rules::audit_query_limit(page.limit, MAX_PAGE_SIZE).ok_or(CommandLedgerError::Invalid)?;
    let mut filter = doc! { "command_id": command_id.as_str() };
    if let Some(cursor) = &page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    let values = find(filter, query_limit)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    decode_page(&values, command_id, page.limit, schema_version)
}

// formal: core — Apply the audit command and continuation rules to decoded MongoDB rows. | command_authorization_audit::rules::audit_page_boundary
pub fn decode_page(
    values: &[Document],
    command_id: &AgentCommandId,
    limit: u16,
    schema_version: i64,
) -> Result<Page<CommandAuthorizationAudit>, CommandLedgerError> {
    rules::audit_query_limit(limit, MAX_PAGE_SIZE).ok_or(CommandLedgerError::Invalid)?;
    let mut items: Vec<_> = values
        .iter()
        .map(|row| read(row, schema_version))
        .collect::<Result<_, _>>()?;
    if items
        .iter()
        .any(|item| !rules::audit_command_matches(command_id.as_str(), item.command_id.as_str()))
    {
        return Err(CommandLedgerError::Corrupt);
    }
    let next = rules::audit_page_boundary(items.len(), usize::from(limit)).map(|index| {
        items.truncate(index + 1);
        items[index].id.clone()
    });
    Ok(Page { items, next })
}

#[cfg(test)]
mod tests;
