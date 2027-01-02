//! Multi-collection ordered MongoDB 8.0 `bulk_write` batch for retirement
//! transactions, with automatic sequential fallback on pre-8.0 servers.

use cma_core_store::retirement_bulk_rules::{
    check_retirement_bulk, check_retirement_update, retirement_bulk_duplicate,
    RetirementWriteOutcome, RetirementWriteRefusal,
};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Document, RawDocumentBuf};
use mongodb::error::{ErrorKind, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::options::{
    InsertOneModel, ReplaceOneModel, UpdateModifications, UpdateOneModel, WriteModel,
};
use mongodb::results::VerboseBulkWriteResult;
use mongodb::{Client, ClientSession, Namespace};

use super::debt_writer_error;
use crate::store::outbox_debts::WriterError;
use crate::store::sandbox_mongo::is_duplicate_key;
use crate::store::sandbox_transactions::ApplyError;

pub(in crate::store) use cma_core_store::retirement_bulk_rules::WriteCheck;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::store) enum WriteErrorClass {
    Default,
    OutboxDebt,
    SandboxEvent,
    SegmentedLog,
    OperationClaim,
}

pub(in crate::store) struct PlannedWrite {
    pub model: WriteModel,
    pub check: WriteCheck,
    pub error_class: WriteErrorClass,
}

#[derive(Default)]
pub(in crate::store) struct RetirementWriteBatch {
    writes: Vec<PlannedWrite>,
}

impl RetirementWriteBatch {
    pub(in crate::store) fn with_capacity(capacity: usize) -> Self {
        Self {
            writes: Vec::with_capacity(capacity),
        }
    }

    pub(in crate::store) fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    pub(in crate::store) fn push_insert(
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

    pub(in crate::store) fn push_update_one(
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

    pub(in crate::store) fn push_replace_one(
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

    pub(in crate::store) fn extend(&mut self, other: Self) {
        self.writes.extend(other.writes);
    }

    /// Atomically activate `GuardPending -> Pending` on `PoolClaimCleanup` rows
    /// in the same retirement transaction, preserving original `op_id` and `op_fence`.
    pub(in crate::store) fn push_pool_claim_activations(
        &mut self,
        db: &str,
        debt_keys: Vec<String>,
        now_ms: i64,
    ) {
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

    pub(in crate::store) async fn execute(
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
pub(in crate::store) fn raw_doc_to_exact_document(
    raw: &RawDocumentBuf,
) -> Result<Document, ApplyError> {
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

// formal: open — Pass the original update acknowledgement of each planned index to cma_core_store::retirement_bulk_rules::check_retirement_bulk, then convert the returned refusal.
fn verify_bulk_results(
    writes: &[PlannedWrite],
    result: &VerboseBulkWriteResult,
) -> Result<(), ApplyError> {
    let outcomes: Vec<_> = writes
        .iter()
        .enumerate()
        .map(|(index, planned)| RetirementWriteOutcome {
            check: planned.check,
            acknowledgement: result
                .update_results
                .get(&index)
                .map(|update| (update.matched_count, update.upserted_id.is_some())),
        })
        .collect();
    check_retirement_bulk(&outcomes).map_err(write_refusal)
}

// formal: open — Pass the original driver error facts to cma_core_store::retirement_bulk_rules::retirement_bulk_duplicate and apply the existing planned write class for the selected index.
fn classify_bulk_error(writes: &[PlannedWrite], error: mongodb::error::Error) -> ApplyError {
    if let ErrorKind::BulkWrite(batch) = error.kind.as_ref() {
        let errors: Vec<_> = batch
            .write_errors
            .iter()
            .map(|(&index, write_error)| (index, write_error.code))
            .collect();
        let duplicate = retirement_bulk_duplicate(
            error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
            !batch.write_concern_errors.is_empty(),
            &errors,
            writes.len(),
        );
        if let Some(index) = duplicate {
            return classify_duplicate_error(writes[index].error_class, error);
        }
    }
    ApplyError::Driver(error)
}

fn classify_duplicate_error(class: WriteErrorClass, error: mongodb::error::Error) -> ApplyError {
    match class {
        WriteErrorClass::OutboxDebt => debt_writer_error(WriterError::Mongo(error)),
        WriteErrorClass::SandboxEvent => ApplyError::Domain(SandboxStoreError::SequenceConflict),
        WriteErrorClass::SegmentedLog => ApplyError::Domain(SandboxStoreError::Conflict),
        WriteErrorClass::OperationClaim => {
            cma_core_store::operation_claims::folded_retirement::operation_claim_collision(error)
        }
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

// formal: open — Delegate outcome checking to cma_core_store::retirement_bulk_rules::check_retirement_update and convert the returned refusal.
fn check_update(check: WriteCheck, matched_count: u64, upserted: bool) -> Result<(), ApplyError> {
    check_retirement_update(check, matched_count, upserted).map_err(write_refusal)
}

// formal: open — Convert the three proved write refusals into existing transaction and command errors.
fn write_refusal(refusal: RetirementWriteRefusal) -> ApplyError {
    ApplyError::Domain(match refusal {
        RetirementWriteRefusal::Conflict => SandboxStoreError::Conflict,
        RetirementWriteRefusal::CommandConflict => {
            SandboxStoreError::Corrupt(CommandLedgerError::Conflict.to_string())
        }
        RetirementWriteRefusal::ActiveProofMissing => {
            SandboxStoreError::Corrupt("Agent log active proof write did not apply".into())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{doc, Bson};
    use mongodb::error::{BulkWriteError, WriteConcernError, WriteError, WriteFailure};
    use mongodb::results::UpdateResult;

    fn plan(check: WriteCheck, error_class: WriteErrorClass) -> PlannedWrite {
        let model = InsertOneModel::builder()
            .namespace(Namespace::new("retirement", "children"))
            .document(doc! {})
            .build();
        PlannedWrite {
            model: WriteModel::InsertOne(model),
            check,
            error_class,
        }
    }

    #[test]
    fn actual_bulk_and_single_acknowledgements_preserve_the_first_refusal() {
        let mut result = VerboseBulkWriteResult::default();
        let mut matched = UpdateResult::default();
        matched.matched_count = 1;
        result.update_results.insert(1, matched);
        let mut upserted = UpdateResult::default();
        upserted.upserted_id = Some(Bson::String("active-proof".into()));
        result.update_results.insert(2, upserted);
        let mut writes = [
            plan(WriteCheck::None, WriteErrorClass::SandboxEvent),
            plan(WriteCheck::MatchedOne, WriteErrorClass::Default),
            plan(WriteCheck::MatchedOneOrUpserted, WriteErrorClass::Default),
            plan(WriteCheck::MatchedOneCommand, WriteErrorClass::Default),
        ];

        assert!(matches!(
            verify_bulk_results(&writes, &result),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == CommandLedgerError::Conflict.to_string()
        ));
        writes[2].check = WriteCheck::MatchedOne;
        assert!(matches!(
            verify_bulk_results(&writes, &result),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
        writes[2].check = WriteCheck::MatchedOneOrUpserted;
        assert!(verify_bulk_results(&writes[..3], &result).is_ok());
        assert!(matches!(
            check_update(WriteCheck::MatchedOneCommand, 0, true),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == CommandLedgerError::Conflict.to_string()
        ));
        assert!(check_update(WriteCheck::MatchedOneOrUpserted, 0, true).is_ok());
    }

    #[test]
    fn actual_bulk_error_uses_only_the_earliest_planned_write() {
        let writes = [
            plan(WriteCheck::None, WriteErrorClass::Default),
            plan(WriteCheck::None, WriteErrorClass::SandboxEvent),
            plan(WriteCheck::None, WriteErrorClass::SegmentedLog),
        ];
        let write_error = |code| -> WriteError {
            mongodb::bson::deserialize_from_document(
                doc! { "code": code, "errmsg": "write failed" },
            )
            .expect("valid synthetic write error")
        };
        let mut batch = BulkWriteError::default();
        batch.write_errors.insert(2, write_error(11_000));
        batch.write_errors.insert(1, write_error(6));
        assert!(matches!(
            classify_bulk_error(&writes, ErrorKind::BulkWrite(batch.clone()).into()),
            ApplyError::Driver(error) if matches!(
                error.kind.as_ref(), ErrorKind::BulkWrite(actual)
                    if actual.write_errors[&1].code == 6 && actual.write_errors[&2].code == 11_000
            )
        ));
        batch.write_errors.insert(1, write_error(11_000));
        assert!(matches!(
            classify_bulk_error(&writes, ErrorKind::BulkWrite(batch.clone()).into()),
            ApplyError::Domain(SandboxStoreError::SequenceConflict)
        ));
        assert!(matches!(
            classify_bulk_error(&writes[..1], ErrorKind::BulkWrite(batch.clone()).into()),
            ApplyError::Driver(_)
        ));

        let concern: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
            "code": 64_i32, "codeName": "WriteConcernFailed", "errmsg": "synthetic",
        })
        .unwrap();
        let mut with_concern = batch.clone();
        with_concern.write_concern_errors.push(concern);
        assert!(matches!(
            classify_bulk_error(&writes, ErrorKind::BulkWrite(with_concern).into()),
            ApplyError::Driver(error) if matches!(
                error.kind.as_ref(),
                ErrorKind::BulkWrite(failed)
                    if failed.write_concern_errors[0].code == 64 && failed.write_errors[&1].code == 11_000
            )
        ));

        let labelled: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
            "code": 64_i32, "codeName": "WriteConcernFailed", "errmsg": "synthetic",
            "errorLabels": [UNKNOWN_TRANSACTION_COMMIT_RESULT],
        })
        .unwrap();
        let mut uncertain: mongodb::error::Error =
            ErrorKind::Write(WriteFailure::WriteConcernError(labelled)).into();
        // The public SDK fields let this fixture attach the real driver label to
        // the same duplicate-only bulk details without issuing a database write.
        uncertain.kind = Box::new(ErrorKind::BulkWrite(batch));
        assert!(uncertain.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT));
        assert!(matches!(
            classify_bulk_error(&writes, uncertain),
            ApplyError::Driver(error)
                if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
                    && matches!(error.kind.as_ref(), ErrorKind::BulkWrite(failed)
                        if failed.write_concern_errors.is_empty() && failed.write_errors[&1].code == 11_000)
        ));
    }
}
