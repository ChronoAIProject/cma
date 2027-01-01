//! Planned writes of one retirement transaction: one ordered `bulk_write` over
//! several collections, or the same writes one by one before MongoDB 8.0.

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::{agent_io::CommandLedgerError, store::SandboxStoreError};
use layer2_core::{CompensationDebtKind, OutboxStatus};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    error::{Error, ErrorKind, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::{InsertOneModel, ReplaceOneModel, UpdateModifications, UpdateOneModel, WriteModel},
    results::VerboseBulkWriteResult,
    Client, ClientSession, Namespace,
};

use super::{retirement_attempts::OutboxIdentityCollision, ApplyError};
use crate::operation_claims::{folded_retirement::operation_claim_collision, rules::same_bytes};

pub mod rules;
use rules::{
    bulk_write_unsupported, first_refused, index_name_range, outbox_identity_duplicate,
    retirement_write_failure, retirement_write_result, BulkFailure, FailedIndex, RefusedWrite,
    RetirementWriteResult, WriteFailureStep,
};
pub use rules::{WriteCheck, WriteErrorClass};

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
    // formal: blocked — Reserve room for the expected writes. | Rust Vec | No choice here. | retirement_writes::a_batch_keeps_the_order_of_its_writes
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            writes: Vec::with_capacity(capacity),
        }
    }

    // formal: blocked — Report whether any write is planned. | Rust Vec | No choice here. | retirement_writes::a_batch_keeps_the_order_of_its_writes
    pub fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    #[doc(hidden)]
    // formal: no decision — Return the planned writes in their order.
    pub fn planned(&self) -> &[PlannedWrite] {
        &self.writes
    }

    // formal: blocked — Plan one insert without a match check. | MongoDB write model | No choice here. | retirement_writes::a_planned_write_keeps_its_model_its_check_and_its_class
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

    // formal: blocked — Plan one update with the match check of its caller. | MongoDB write model | No choice here. | retirement_writes::a_planned_write_keeps_its_model_its_check_and_its_class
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

    // formal: blocked — Plan one replacement with the match check of its caller. | MongoDB write model | No choice here. | retirement_writes::a_planned_write_keeps_its_model_its_check_and_its_class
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

    // formal: blocked — Append the writes of another batch in their order. | Rust Vec | No choice here. | retirement_writes::a_batch_keeps_the_order_of_its_writes
    pub fn extend(&mut self, other: Self) {
        self.writes.extend(other.writes);
    }

    /// Atomically activate `GuardPending -> Pending` on `PoolClaimCleanup` rows
    /// in the same retirement transaction, preserving original `op_id` and `op_fence`.
    // formal: blocked — Plan one guarded activation for each named cleanup debt. | Layer 2 debt words and BSON | Each update names the debt, its kind and the guard state, and must match one row. | retirement_writes::a_pool_claim_is_activated_only_from_its_guard_state
    pub fn push_pool_claim_activations(&mut self, db: &str, debt_keys: Vec<String>, now_ms: i64) {
        let namespace = Namespace::new(db, "outbox_debts");
        for debt_key in debt_keys {
            self.push_update_one(
                namespace.clone(),
                doc! {
                    "_id": debt_key,
                    "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                    "status": OutboxStatus::GuardPending.as_str(),
                },
                doc! {
                    "$set": {
                        "status": OutboxStatus::Pending.as_str(),
                        "next_attempt_at_ms": now_ms,
                    }
                },
                false,
                WriteCheck::MatchedOne,
                WriteErrorClass::OutboxDebt,
            );
        }
    }

    // formal: core — Send all writes as one ordered request, and one by one only when the server does not know that request. | MongoDB driver | An empty batch sends nothing. Every answer and every other error is checked by its own rule. | sandbox_transactions::retirement_writes::rules::bulk_write_unsupported
    pub async fn execute(
        self,
        client: &Client,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        if self.writes.is_empty() {
            return Ok(());
        }
        let sent = client
            .bulk_write(self.writes.iter().map(|entry| entry.model.clone()))
            .ordered(true)
            .verbose_results()
            .session(&mut *session)
            .await;
        let error = match sent {
            Ok(result) => return verify_bulk_results(&self.writes, &result),
            Err(error) => error,
        };
        if bulk_write_unsupported(bulk_failure(&error)) {
            return execute_sequential(client, session, self.writes).await;
        }
        Err(bulk_write_error(&self.writes, error))
    }
}

/// Convert a hashed `RawDocumentBuf` to a `Document` only when re-encoding
/// reproduces the exact wire bytes so log leaf and head hashes remain identical.
// formal: core — Accept a document only when its encoding gives the stored bytes again. | BSON | A value that BSON cannot read or write is corrupt. | operation_claims::rules::same_bytes
pub fn raw_doc_to_exact_document(raw: &RawDocumentBuf) -> Result<Document, ApplyError> {
    let corrupt = |error: String| ApplyError::Domain(SandboxStoreError::Corrupt(error));
    let document = Document::try_from(raw).map_err(|error| corrupt(error.to_string()))?;
    let encoded =
        RawDocumentBuf::try_from(&document).map_err(|error| corrupt(error.to_string()))?;
    if !same_bytes(encoded.as_bytes(), raw.as_bytes()) {
        return Err(corrupt("agent log BSON roundtrip mismatch".into()));
    }
    Ok(document)
}

#[doc(hidden)]
// formal: blocked — Name the driver errors that can mean an old server. | MongoDB driver error | Every other error keeps its own name. | retirement_writes::only_an_old_server_gets_the_writes_one_by_one
pub fn bulk_failure(error: &Error) -> BulkFailure {
    match error.kind.as_ref() {
        ErrorKind::IncompatibleServer { .. } => BulkFailure::IncompatibleServer,
        ErrorKind::Command(command) => BulkFailure::Command(command.code),
        _ => BulkFailure::Other,
    }
}

#[doc(hidden)]
// formal: core — Check every write of the answered request in its order. | MongoDB driver results | A write without an update result matched nothing. The first failed check is reported. | sandbox_transactions::retirement_writes::rules::retirement_write_result
pub fn verify_bulk_results(
    writes: &[PlannedWrite],
    result: &VerboseBulkWriteResult,
) -> Result<(), ApplyError> {
    for (index, planned) in writes.iter().enumerate() {
        let update = result.update_results.get(&index);
        let matched = update.map_or(0, |update| update.matched_count);
        let upserted = update.is_some_and(|update| update.upserted_id.is_some());
        write_applied(retirement_write_result(planned.check, matched, upserted))?;
    }
    Ok(())
}

#[doc(hidden)]
// formal: core — Report a refused batch by the class of its first refused write. | MongoDB driver error | The driver holds the unknown commit label and the refused writes. | sandbox_transactions::retirement_writes::rules::retirement_write_failure
pub fn bulk_write_error(writes: &[PlannedWrite], error: Error) -> ApplyError {
    let unknown_commit = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    let (concern, first) = first_refused_write(&error);
    let class = first
        .and_then(|(index, _)| writes.get(index))
        .map(|planned| planned.error_class);
    let first_code = first.map(|(_, code)| code);
    let refused = RefusedWrite::InBatch {
        concern,
        first_code,
    };
    let step = retirement_write_failure(unknown_commit, refused, class);
    reported_error(step, error)
}

#[doc(hidden)]
// formal: core — Name the first refused write of a batch and whether its write concern failed. | MongoDB driver error | The driver lists the refused writes in no order. | sandbox_transactions::retirement_writes::rules::first_refused
pub fn first_refused_write(error: &Error) -> (bool, Option<(usize, i32)>) {
    let (concern, refused) = refused_writes(error);
    (concern, first_refused(&refused))
}

// formal: blocked — Read the position and the code of every refused write of a batch. | MongoDB driver error | No choice here. No other error names a position. | retirement_writes::the_first_refused_write_of_a_batch_decides_its_error
fn refused_writes(error: &Error) -> (bool, Vec<(usize, i32)>) {
    let ErrorKind::BulkWrite(batch) = error.kind.as_ref() else {
        return (false, Vec::new());
    };
    let refused = batch.write_errors.iter();
    let refused = refused.map(|(index, write)| (*index, write.code));
    (!batch.write_concern_errors.is_empty(), refused.collect())
}

#[doc(hidden)]
// formal: core — Report one refused write by its own class. | MongoDB driver error | The driver holds the unknown commit label, and the shared check reads the duplicate key code. | sandbox_transactions::retirement_writes::rules::retirement_write_failure
pub fn single_write_error(class: WriteErrorClass, error: Error) -> ApplyError {
    let unknown_commit = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    let duplicate_key = is_duplicate_key(&error);
    let refused = RefusedWrite::Single { duplicate_key };
    let step = retirement_write_failure(unknown_commit, refused, Some(class));
    reported_error(step, error)
}

#[doc(hidden)]
// formal: blocked — Give each decided failure its stored error. | Layer 2 store error and MongoDB driver error | One error for each step. The outbox and claim markers keep the driver error. | retirement_writes::each_failure_step_keeps_its_error
pub fn reported_error(step: WriteFailureStep, error: Error) -> ApplyError {
    match step {
        WriteFailureStep::Driver => ApplyError::Driver(error),
        WriteFailureStep::OutboxDebt => outbox_write_error(error),
        WriteFailureStep::SequenceConflict => {
            ApplyError::Domain(SandboxStoreError::SequenceConflict)
        }
        WriteFailureStep::Conflict => ApplyError::Domain(SandboxStoreError::Conflict),
        WriteFailureStep::OperationClaim => operation_claim_collision(error),
    }
}

/// The driver error of an outbox write, marked when another writer already stored its identity.
// formal: core — Mark only a duplicate of the two outbox identity indexes. | MongoDB driver error | The driver holds the unknown commit label and the refused writes. The marker keeps the driver error. | sandbox_transactions::retirement_writes::rules::outbox_identity_duplicate
pub fn outbox_write_error(error: Error) -> ApplyError {
    let unknown_commit = error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT);
    let (concern, writes) = failed_indexes(&error);
    if outbox_identity_duplicate(unknown_commit, concern, &writes) {
        return ApplyError::Driver(Error::custom(OutboxIdentityCollision(error)));
    }
    ApplyError::Driver(error)
}

#[doc(hidden)]
// formal: blocked — Read the code and the index name of every refused write. | MongoDB driver error and server message | Other errors name no write. | retirement_writes::only_the_two_outbox_identity_indexes_are_marked
pub fn failed_indexes(error: &Error) -> (bool, Vec<FailedIndex<'_>>) {
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => {
            (false, vec![failed_index(write.code, &write.message)])
        }
        ErrorKind::Command(command) => (false, vec![failed_index(command.code, &command.message)]),
        ErrorKind::InsertMany(batch) => {
            let writes = batch.write_errors.iter().flatten();
            let writes = writes.map(|write| failed_index(write.code, &write.message));
            (batch.write_concern_error.is_some(), writes.collect())
        }
        ErrorKind::BulkWrite(batch) => {
            let writes = batch.write_errors.values();
            let writes = writes.map(|write| failed_index(write.code, &write.message));
            (!batch.write_concern_errors.is_empty(), writes.collect())
        }
        _ => (false, Vec::new()),
    }
}

// formal: core — Name the collection and the index of a duplicate key message. | Rust text slice | The rule gives the exact bytes. They start and end beside an ASCII character, so the text keeps whole characters. | sandbox_transactions::retirement_writes::rules::index_name_range
fn failed_index(code: i32, message: &str) -> FailedIndex<'_> {
    let range = index_name_range(message.as_bytes());
    let index = range.and_then(|(start, end)| message.get(start..end));
    FailedIndex { code, index }
}

// formal: core — Send the writes one by one and stop at the first that did not apply. | MongoDB driver | The caller's transaction holds all of them. | sandbox_transactions::retirement_writes::rules::retirement_write_result
async fn execute_sequential(
    client: &Client,
    session: &mut ClientSession,
    writes: Vec<PlannedWrite>,
) -> Result<(), ApplyError> {
    for planned in writes {
        let check = planned.check;
        let (matched, upserted) = write_one(client, session, planned).await?;
        write_applied(retirement_write_result(check, matched, upserted))?;
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Send one planned write and return what it matched. | MongoDB driver | An insert matches nothing. A model that no batch plans is corrupt before it is sent. | retirement_writes::a_lost_server_and_an_unplanned_model_change_nothing
pub async fn write_one(
    client: &Client,
    session: &mut ClientSession,
    planned: PlannedWrite,
) -> Result<(u64, bool), ApplyError> {
    let class = planned.error_class;
    let refused = |error| single_write_error(class, error);
    let documents = |namespace: &Namespace| {
        let database = client.database(&namespace.db);
        database.collection::<Document>(&namespace.coll)
    };
    let result = match planned.model {
        WriteModel::InsertOne(model) => {
            let rows = documents(&model.namespace);
            let insert = rows.insert_one(model.document).session(session);
            insert.await.map_err(refused)?;
            return Ok((0, false));
        }
        WriteModel::UpdateOne(model) => {
            let rows = documents(&model.namespace);
            rows.update_one(model.filter, model.update)
                .upsert(model.upsert.unwrap_or(false))
                .session(session)
                .await
        }
        WriteModel::ReplaceOne(model) => {
            let rows = documents(&model.namespace);
            rows.replace_one(model.filter, model.replacement)
                .upsert(model.upsert.unwrap_or(false))
                .session(session)
                .await
        }
        _ => {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "unsupported retirement bulk write model".into(),
            )));
        }
    }
    .map_err(refused)?;
    Ok((result.matched_count, result.upserted_id.is_some()))
}

#[doc(hidden)]
// formal: blocked — Give each failed check its stored error. | Layer 2 store and command errors | One error for each result. | retirement_writes::each_failed_check_keeps_its_error
pub fn write_applied(result: RetirementWriteResult) -> Result<(), ApplyError> {
    let error = match result {
        RetirementWriteResult::Applied => return Ok(()),
        RetirementWriteResult::Conflict => SandboxStoreError::Conflict,
        RetirementWriteResult::CommandConflict => {
            SandboxStoreError::Corrupt(CommandLedgerError::Conflict.to_string())
        }
        RetirementWriteResult::ProofMissing => {
            SandboxStoreError::Corrupt("Agent log active proof write did not apply".into())
        }
    };
    Err(ApplyError::Domain(error))
}
