//! Multi-collection ordered MongoDB 8.0 `bulk_write` batch for retirement
//! transactions, with automatic sequential fallback on pre-8.0 servers.

use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Document, RawDocumentBuf};
use mongodb::error::{ErrorKind, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::options::{
    InsertOneModel, ReplaceOneModel, UpdateModifications, UpdateOneModel, WriteModel,
};
use mongodb::results::VerboseBulkWriteResult;
use mongodb::{Client, ClientSession, Namespace};

use super::{retirement_attempts::OutboxIdentityCollision, ApplyError};
use crate::operation_claims::folded_retirement::operation_claim_collision;
use cma_kit_mongo::transactions::is_duplicate_key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteCheck {
    None,
    MatchedOne,
    MatchedOneCommand,
    MatchedOneOrUpserted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteErrorClass {
    Default,
    OutboxDebt,
    SandboxEvent,
    SegmentedLog,
    OperationClaim,
}

pub struct PlannedWrite {
    pub model: WriteModel,
    pub check: WriteCheck,
    pub error_class: WriteErrorClass,
}

#[derive(Default)]
pub struct RetirementWriteBatch {
    writes: Vec<PlannedWrite>,
}

impl RetirementWriteBatch {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            writes: Vec::with_capacity(capacity),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    pub fn push_insert(
        &mut self,
        namespace: Namespace,
        document: Document,
        error_class: WriteErrorClass,
    ) {
        let model = InsertOneModel::builder()
            .namespace(namespace)
            .document(document)
            .build();
        self.writes.push(PlannedWrite {
            model: WriteModel::InsertOne(model),
            check: WriteCheck::None,
            error_class,
        });
    }

    pub fn push_update_one(
        &mut self,
        namespace: Namespace,
        filter: Document,
        update: impl Into<UpdateModifications>,
        upsert: bool,
        check: WriteCheck,
        error_class: WriteErrorClass,
    ) {
        let model = UpdateOneModel::builder()
            .namespace(namespace)
            .filter(filter)
            .update(update.into())
            .upsert(upsert)
            .build();
        self.writes.push(PlannedWrite {
            model: WriteModel::UpdateOne(model),
            check,
            error_class,
        });
    }

    pub fn push_replace_one(
        &mut self,
        namespace: Namespace,
        filter: Document,
        replacement: Document,
        upsert: bool,
        check: WriteCheck,
        error_class: WriteErrorClass,
    ) {
        let model = ReplaceOneModel::builder()
            .namespace(namespace)
            .filter(filter)
            .replacement(replacement)
            .upsert(upsert)
            .build();
        self.writes.push(PlannedWrite {
            model: WriteModel::ReplaceOne(model),
            check,
            error_class,
        });
    }

    pub fn extend(&mut self, other: Self) {
        self.writes.extend(other.writes);
    }

    /// Atomically activate `GuardPending -> Pending` on `PoolClaimCleanup` rows
    /// in the same retirement transaction, preserving original `op_id` and `op_fence`.
    pub fn push_pool_claim_activations(&mut self, db: &str, debt_keys: Vec<String>, now_ms: i64) {
        if debt_keys.is_empty() {
            return;
        }
        let namespace = Namespace::new(db, "outbox_debts");
        for debt_key in debt_keys {
            self.push_update_one(
                namespace.clone(),
                mongodb::bson::doc! {
                    "_id": debt_key,
                    "kind": layer2_core::CompensationDebtKind::PoolClaimCleanup.as_str(),
                    "status": layer2_core::OutboxStatus::GuardPending.as_str(),
                },
                mongodb::bson::doc! {
                    "$set": {
                        "status": layer2_core::OutboxStatus::Pending.as_str(),
                        "next_attempt_at_ms": now_ms,
                    }
                },
                false,
                WriteCheck::MatchedOne,
                WriteErrorClass::OutboxDebt,
            );
        }
    }

    pub async fn execute(
        self,
        client: &Client,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        if self.writes.is_empty() {
            return Ok(());
        }
        match client
            .bulk_write(self.writes.iter().map(|entry| entry.model.clone()))
            .ordered(true)
            .verbose_results()
            .session(&mut *session)
            .await
        {
            Ok(result) => verify_bulk_results(&self.writes, &result),
            Err(error) if is_bulk_write_unsupported(&error) => {
                execute_sequential(client, session, self.writes).await
            }
            Err(error) => Err(classify_bulk_error(&self.writes, error)),
        }
    }
}

/// Convert a hashed `RawDocumentBuf` to a `Document` only when re-encoding
/// reproduces the exact wire bytes so log leaf and head hashes remain identical.
pub fn raw_doc_to_exact_document(raw: &RawDocumentBuf) -> Result<Document, ApplyError> {
    let document = Document::try_from(raw)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let roundtripped = RawDocumentBuf::try_from(&document)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if roundtripped.as_bytes() != raw.as_bytes() {
        return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
            "agent log BSON roundtrip mismatch".into(),
        )));
    }
    Ok(document)
}

fn is_bulk_write_unsupported(error: &mongodb::error::Error) -> bool {
    match error.kind.as_ref() {
        ErrorKind::IncompatibleServer { .. } => true,
        ErrorKind::Command(command) if command.code == 59 => true,
        _ => false,
    }
}

fn verify_bulk_results(
    writes: &[PlannedWrite],
    result: &VerboseBulkWriteResult,
) -> Result<(), ApplyError> {
    for (idx, planned) in writes.iter().enumerate() {
        match planned.check {
            WriteCheck::None => {}
            WriteCheck::MatchedOne => {
                let matched = result
                    .update_results
                    .get(&idx)
                    .map_or(0, |update| update.matched_count);
                if matched != 1 {
                    return Err(ApplyError::Domain(SandboxStoreError::Conflict));
                }
            }
            WriteCheck::MatchedOneCommand => {
                let matched = result
                    .update_results
                    .get(&idx)
                    .map_or(0, |update| update.matched_count);
                if matched != 1 {
                    return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                        CommandLedgerError::Conflict.to_string(),
                    )));
                }
            }
            WriteCheck::MatchedOneOrUpserted => {
                let applied = result.update_results.get(&idx).is_some_and(|update| {
                    update.matched_count == 1 || update.upserted_id.is_some()
                });
                if !applied {
                    return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                        "Agent log active proof write did not apply".into(),
                    )));
                }
            }
        }
    }
    Ok(())
}

fn classify_bulk_error(writes: &[PlannedWrite], error: mongodb::error::Error) -> ApplyError {
    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        return ApplyError::Driver(error);
    }
    if let ErrorKind::BulkWrite(batch) = error.kind.as_ref() {
        if batch.write_concern_errors.is_empty() && !batch.write_errors.is_empty() {
            if let Some((&idx, write_error)) = batch.write_errors.iter().min_by_key(|(idx, _)| *idx)
            {
                if write_error.code == 11_000 {
                    if let Some(planned) = writes.get(idx) {
                        return classify_duplicate_error(planned.error_class, error);
                    }
                }
            }
        }
    }
    ApplyError::Driver(error)
}

fn classify_duplicate_error(class: WriteErrorClass, error: mongodb::error::Error) -> ApplyError {
    match class {
        WriteErrorClass::OutboxDebt => outbox_write_error(error),
        WriteErrorClass::SandboxEvent => ApplyError::Domain(SandboxStoreError::SequenceConflict),
        WriteErrorClass::SegmentedLog => ApplyError::Domain(SandboxStoreError::Conflict),
        WriteErrorClass::OperationClaim => operation_claim_collision(error),
        WriteErrorClass::Default => ApplyError::Driver(error),
    }
}

fn map_single_error(class: WriteErrorClass, error: mongodb::error::Error) -> ApplyError {
    if !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) && is_duplicate_key(&error) {
        classify_duplicate_error(class, error)
    } else {
        ApplyError::Driver(error)
    }
}

async fn execute_sequential(
    client: &Client,
    session: &mut ClientSession,
    writes: Vec<PlannedWrite>,
) -> Result<(), ApplyError> {
    for planned in writes {
        match planned.model {
            WriteModel::InsertOne(model) => {
                client
                    .database(&model.namespace.db)
                    .collection::<Document>(&model.namespace.coll)
                    .insert_one(model.document)
                    .session(&mut *session)
                    .await
                    .map_err(|error| map_single_error(planned.error_class, error))?;
            }
            WriteModel::UpdateOne(model) => {
                let result = client
                    .database(&model.namespace.db)
                    .collection::<Document>(&model.namespace.coll)
                    .update_one(model.filter, model.update)
                    .upsert(model.upsert.unwrap_or(false))
                    .session(&mut *session)
                    .await
                    .map_err(|error| map_single_error(planned.error_class, error))?;
                check_update(
                    planned.check,
                    result.matched_count,
                    result.upserted_id.is_some(),
                )?;
            }
            WriteModel::ReplaceOne(model) => {
                let result = client
                    .database(&model.namespace.db)
                    .collection::<Document>(&model.namespace.coll)
                    .replace_one(model.filter, model.replacement)
                    .upsert(model.upsert.unwrap_or(false))
                    .session(&mut *session)
                    .await
                    .map_err(|error| map_single_error(planned.error_class, error))?;
                check_update(
                    planned.check,
                    result.matched_count,
                    result.upserted_id.is_some(),
                )?;
            }
            _ => {
                return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                    "unsupported retirement bulk write model".into(),
                )));
            }
        }
    }
    Ok(())
}

fn check_update(check: WriteCheck, matched_count: u64, upserted: bool) -> Result<(), ApplyError> {
    match check {
        WriteCheck::None => Ok(()),
        WriteCheck::MatchedOne => {
            if matched_count == 1 {
                Ok(())
            } else {
                Err(ApplyError::Domain(SandboxStoreError::Conflict))
            }
        }
        WriteCheck::MatchedOneCommand => {
            if matched_count == 1 {
                Ok(())
            } else {
                Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                    CommandLedgerError::Conflict.to_string(),
                )))
            }
        }
        WriteCheck::MatchedOneOrUpserted => {
            if matched_count == 1 || upserted {
                Ok(())
            } else {
                Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                    "Agent log active proof write did not apply".into(),
                )))
            }
        }
    }
}

/// The driver error of an outbox write, marked when another writer already stored its identity.
pub fn outbox_write_error(error: mongodb::error::Error) -> ApplyError {
    if is_outbox_identity_collision(&error) {
        return ApplyError::Driver(mongodb::error::Error::custom(OutboxIdentityCollision(
            error,
        )));
    }
    ApplyError::Driver(error)
}

fn is_outbox_identity_collision(error: &mongodb::error::Error) -> bool {
    use mongodb::error::{ErrorKind, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT};
    let matches = |code, message: &str| {
        let Some((_, constraint)) = message.split_once(" collection: ") else {
            return false;
        };
        let constraint = constraint.split_once(" dup key:").map(|(index, _)| index);
        code == 11000
            && constraint.is_some_and(|index| {
                index
                    .rsplit_once('.')
                    .is_some_and(|(_, collection_and_index)| {
                        matches!(
                            collection_and_index,
                            "outbox_debts index: _id_" | "outbox_debts index: debt_key_1"
                        )
                    })
            })
    };
    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        return false;
    }
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => matches(write.code, &write.message),
        ErrorKind::Command(command) => matches(command.code, &command.message),
        ErrorKind::InsertMany(batch) if batch.write_concern_error.is_none() => {
            batch.write_errors.as_ref().is_some_and(|writes| {
                !writes.is_empty()
                    && writes
                        .iter()
                        .all(|write| matches(write.code, &write.message))
            })
        }
        ErrorKind::BulkWrite(batch) if batch.write_concern_errors.is_empty() => {
            !batch.write_errors.is_empty()
                && batch
                    .write_errors
                    .values()
                    .all(|write| matches(write.code, &write.message))
        }
        _ => false,
    }
}
