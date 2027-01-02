//! Collapse command writes across distinct collections into one ordered
//! MongoDB 8.0 `bulkWrite` RTT with clean sequential fallback on older servers.
use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservation};
use mongodb::bson::{doc, Document};
use mongodb::error::{
    Error, ErrorKind, PartialBulkWriteResult, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT,
};
use mongodb::options::{InsertOneModel, UpdateOneModel, WriteModel};
use mongodb::results::VerboseBulkWriteResult;
use mongodb::{ClientSession, Namespace};

use super::super::super::member_write_diagnostics::driver_code;
use super::super::super::sandbox_mongo::{
    is_duplicate_key, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::super::retry::OperationClaimWrite;
use super::super::ApplyError;
use super::fences::{log_fence_refusal, require_admission_fence};

const COMMAND_NOT_FOUND: i32 = 59;

pub(super) enum OrderWrite {
    Update { previous_order: i64, order: i64 },
    Insert { order: i64 },
}

pub(super) struct CommandInsert {
    pub(super) audit: Option<Document>,
    pub(super) command: Document,
}

pub(super) struct ReservationWrites<'a> {
    pub(super) agent_id: &'a str,
    pub(super) agent_fence: Document,
    pub(super) parent_fence: Option<Document>,
    pub(super) response_fence: Option<&'a Document>,
    pub(super) order_write: OrderWrite,
    pub(super) first: CommandInsert,
    pub(super) replacement: Option<CommandInsert>,
    pub(super) direct_claim_doc: Option<Document>,
    pub(super) request: &'a CommandReservation,
    pub(super) agent_revision: u64,
    pub(super) parent_revision: u64,
}

#[derive(Clone, Copy)]
struct FencedUpdate {
    index: usize,
    condition: &'static str,
}

pub(super) async fn commit_writes(
    store: &MongoSandboxStore,
    writes: ReservationWrites<'_>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let operation_claim = if writes.direct_claim_doc.is_some() {
        None
    } else {
        OperationClaimWrite::from_reservation(&writes.request.key_sha256, &writes.first.command)?
    };
    if let Some(op_claim) = &operation_claim {
        op_claim.completion().clear_sealed();
    }
    let (models, fenced_updates, insert_indices, op_claim_index) =
        build_models(store, &writes, operation_claim.as_ref());
    let op_claim_is_insert = writes.direct_claim_doc.is_some()
        || operation_claim
            .as_ref()
            .is_some_and(OperationClaimWrite::is_insert);
    match try_ordered_writes(store, models, session).await {
        Ok(Some(verbose)) => {
            let op_sealed = verify_verbose(
                &verbose,
                &fenced_updates,
                &insert_indices,
                op_claim_index,
                op_claim_is_insert,
                &writes,
            )?;
            if let Some(op_claim) = operation_claim.as_ref().filter(|_| op_sealed) {
                op_claim.completion().mark_sealed();
            }
            Ok(())
        }
        Ok(None) => {
            let op_sealed =
                apply_sequential(store, writes, operation_claim.as_ref(), session).await?;
            if let Some(op_claim) = operation_claim.as_ref().filter(|_| op_sealed) {
                op_claim.completion().mark_sealed();
            }
            Ok(())
        }
        Err(error) => Err(map_bulk_error(
            error,
            &fenced_updates,
            operation_claim.as_ref(),
            op_claim_index,
            &writes,
        )),
    }
}

/// Only an unsupported command allows sequential fallback in this transaction.
pub(in crate::store::agent_commands) async fn try_ordered_writes(
    store: &MongoSandboxStore,
    models: Vec<WriteModel>,
    session: &mut ClientSession,
) -> Result<Option<VerboseBulkWriteResult>, Error> {
    match store
        .client
        .bulk_write(models)
        .ordered(true)
        .verbose_results()
        .session(session)
        .await
    {
        Ok(result) => Ok(Some(result)),
        Err(error) if is_bulk_write_unsupported(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn build_models(
    store: &MongoSandboxStore,
    writes: &ReservationWrites<'_>,
    operation_claim: Option<&OperationClaimWrite>,
) -> (
    Vec<WriteModel>,
    Vec<FencedUpdate>,
    Vec<usize>,
    Option<usize>,
) {
    let mut models = Vec::with_capacity(9);
    let mut fenced_updates = Vec::with_capacity(4);
    let mut insert_indices = Vec::with_capacity(5);
    let admitted = 1 + i64::from(writes.replacement.is_some());

    fenced_updates.push(FencedUpdate {
        index: models.len(),
        condition: "agent_write_fence",
    });
    models.push(
        UpdateOneModel::builder()
            .namespace(store.agents.namespace())
            .filter(writes.agent_fence.clone())
            .update(doc! { "$inc": { "agent_command_admission_fence": admitted } })
            .build()
            .into(),
    );

    if let Some(parent_fence) = &writes.parent_fence {
        fenced_updates.push(FencedUpdate {
            index: models.len(),
            condition: "sandbox_write_fence",
        });
        models.push(
            UpdateOneModel::builder()
                .namespace(store.sandboxes.namespace())
                .filter(parent_fence.clone())
                .update(doc! { "$inc": { "agent_command_admission_fence": 1_i64 } })
                .build()
                .into(),
        );
    }

    // Lock the source only after all admission reads, together with the
    // resource fences. A missed update aborts the entire reservation.
    if let Some(filter) = writes.response_fence {
        fenced_updates.push(FencedUpdate {
            index: models.len(),
            condition: "response_fence",
        });
        models.push(
            UpdateOneModel::builder()
                .namespace(store.agent_commands.namespace())
                .filter(filter.clone())
                .update(doc! {"$inc": {"explicit_control_admission_fence": 1_i64}})
                .build()
                .into(),
        );
    }

    match writes.order_write {
        OrderWrite::Update {
            previous_order,
            order,
        } => {
            fenced_updates.push(FencedUpdate {
                index: models.len(),
                condition: "command_order_fence",
            });
            models.push(
                UpdateOneModel::builder()
                    .namespace(store.agent_command_orders.namespace())
                    .filter(doc! { "_id": writes.agent_id, "last_order": previous_order })
                    .update(doc! { "$set": { "last_order": order } })
                    .build()
                    .into(),
            );
        }
        OrderWrite::Insert { order } => {
            insert_indices.push(models.len());
            models.push(
                InsertOneModel::builder()
                    .namespace(store.agent_command_orders.namespace())
                    .document(doc! {
                        "_id": writes.agent_id,
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "last_order": order,
                    })
                    .build()
                    .into(),
            );
        }
    }

    for insert in std::iter::once(&writes.first).chain(&writes.replacement) {
        if let Some(audit) = &insert.audit {
            insert_indices.push(models.len());
            models.push(
                InsertOneModel::builder()
                    .namespace(store.command_authorization_audits.namespace())
                    .document(audit.clone())
                    .build()
                    .into(),
            );
        }
        insert_indices.push(models.len());
        models.push(
            InsertOneModel::builder()
                .namespace(store.agent_commands.namespace())
                .document(insert.command.clone())
                .build()
                .into(),
        );
    }

    let op_claim_index = if let Some(claim_doc) = &writes.direct_claim_doc {
        let index = models.len();
        insert_indices.push(index);
        models.push(
            InsertOneModel::builder()
                .namespace(Namespace::new(
                    &store.agents.namespace().db,
                    cma_core_store::operation_claims::OPERATIONS,
                ))
                .document(claim_doc.clone())
                .build()
                .into(),
        );
        Some(index)
    } else {
        operation_claim.map(|op_claim| {
            let index = models.len();
            if op_claim.is_insert() {
                insert_indices.push(index);
            }
            models.push(op_claim.write_model(&store.agents.namespace().db));
            index
        })
    };

    (models, fenced_updates, insert_indices, op_claim_index)
}

fn verify_verbose(
    verbose: &VerboseBulkWriteResult,
    fenced_updates: &[FencedUpdate],
    insert_indices: &[usize],
    op_claim_index: Option<usize>,
    op_claim_is_insert: bool,
    writes: &ReservationWrites<'_>,
) -> Result<bool, ApplyError> {
    for fence in fenced_updates {
        let matched = verbose
            .update_results
            .get(&fence.index)
            .is_some_and(|result| result.matched_count == 1);
        if !matched {
            log_fence_refusal(
                fence.condition,
                writes.request,
                writes.agent_revision,
                writes.parent_revision,
                Some(false),
                None,
            );
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    if insert_indices
        .iter()
        .any(|index| !verbose.insert_results.contains_key(index))
    {
        return Err(CommandLedgerError::Corrupt.into());
    }
    let op_sealed = if op_claim_is_insert {
        op_claim_index.is_some()
    } else {
        op_claim_index.is_some_and(|index| {
            verbose
                .update_results
                .get(&index)
                .is_some_and(|result| result.matched_count == 1)
        })
    };
    Ok(op_sealed)
}

fn map_bulk_error(
    mut error: Error,
    fenced_updates: &[FencedUpdate],
    operation_claim: Option<&OperationClaimWrite>,
    op_claim_index: Option<usize>,
    writes: &ReservationWrites<'_>,
) -> ApplyError {
    let mut failed_index = None;
    let mut replacement = None;
    if let ErrorKind::BulkWrite(bulk) = error.kind.as_ref() {
        let first_write = bulk
            .write_errors
            .iter()
            .min_by_key(|(index, _)| *index)
            .map(|(index, write)| (*index, write.clone()));
        let limit = first_write.as_ref().map_or(usize::MAX, |(index, _)| *index);
        if let Some(PartialBulkWriteResult::Verbose(partial)) = &bulk.partial_result {
            for fence in fenced_updates {
                if fence.index >= limit {
                    break;
                }
                if !partial
                    .update_results
                    .get(&fence.index)
                    .is_some_and(|result| result.matched_count == 1)
                {
                    log_fence_refusal(
                        fence.condition,
                        writes.request,
                        writes.agent_revision,
                        writes.parent_revision,
                        Some(false),
                        None,
                    );
                    return CommandLedgerError::Conflict.into();
                }
            }
        }
        if let Some((index, write)) = first_write {
            failed_index = Some(index);
            replacement = Some(ErrorKind::Write(WriteFailure::WriteError(write)));
        } else if let Some(wc) = bulk.write_concern_errors.first() {
            replacement = Some(ErrorKind::Write(WriteFailure::WriteConcernError(
                wc.clone(),
            )));
        }
    }
    if let Some(kind) = replacement {
        *error.kind = kind;
    }
    if failed_index == op_claim_index {
        if writes.direct_claim_doc.is_some()
            && !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
            && is_duplicate_key(&error)
        {
            return CommandLedgerError::Conflict.into();
        }
        if operation_claim.is_some_and(|op_claim| op_claim.mark_duplicate_fallback(&error)) {
            return CommandLedgerError::Conflict.into();
        }
    }
    if let Some(fence) = failed_index.and_then(|index| {
        fenced_updates
            .iter()
            .find(|fence| fence.index == index)
            .copied()
    }) {
        log_fence_refusal(
            fence.condition,
            writes.request,
            writes.agent_revision,
            writes.parent_revision,
            None,
            driver_code(&error),
        );
    }
    ApplyError::Driver(error)
}

fn is_bulk_write_unsupported(error: &Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::IncompatibleServer { .. }
            | ErrorKind::Command(mongodb::error::CommandError {
                code: COMMAND_NOT_FOUND,
                ..
            })
    )
}

async fn apply_sequential(
    store: &MongoSandboxStore,
    writes: ReservationWrites<'_>,
    operation_claim: Option<&OperationClaimWrite>,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let admitted = 1 + i64::from(writes.replacement.is_some());
    let result = store
        .agents
        .update_one(
            writes.agent_fence,
            doc! { "$inc": { "agent_command_admission_fence": admitted } },
        )
        .session(&mut *session)
        .await;
    require_admission_fence(
        result,
        "agent_write_fence",
        writes.request,
        writes.agent_revision,
        writes.parent_revision,
    )?;
    if let Some(parent_fence) = writes.parent_fence {
        let result = store
            .sandboxes
            .update_one(
                parent_fence,
                doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
            )
            .session(&mut *session)
            .await;
        require_admission_fence(
            result,
            "sandbox_write_fence",
            writes.request,
            writes.agent_revision,
            writes.parent_revision,
        )?;
    }
    if let Some(filter) = writes.response_fence {
        let result = store
            .agent_commands
            .update_one(
                filter.clone(),
                doc! {"$inc": {"explicit_control_admission_fence": 1_i64}},
            )
            .session(&mut *session)
            .await;
        require_admission_fence(
            result,
            "response_fence",
            writes.request,
            writes.agent_revision,
            writes.parent_revision,
        )?;
    }
    match writes.order_write {
        OrderWrite::Update {
            previous_order,
            order,
        } => {
            let updated = store
                .agent_command_orders
                .update_one(
                    doc! { "_id": writes.agent_id, "last_order": previous_order },
                    doc! { "$set": { "last_order": order } },
                )
                .session(&mut *session)
                .await;
            require_admission_fence(
                updated,
                "command_order_fence",
                writes.request,
                writes.agent_revision,
                writes.parent_revision,
            )?;
        }
        OrderWrite::Insert { order } => {
            store
                .agent_command_orders
                .insert_one(doc! {
                    "_id": writes.agent_id,
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "last_order": order,
                })
                .session(&mut *session)
                .await?;
        }
    }
    for insert in std::iter::once(writes.first).chain(writes.replacement) {
        if let Some(audit) = insert.audit {
            store
                .command_authorization_audits
                .insert_one(audit)
                .session(&mut *session)
                .await?;
        }
        store
            .agent_commands
            .insert_one(insert.command)
            .session(&mut *session)
            .await?;
    }
    if let Some(claim_doc) = writes.direct_claim_doc {
        let collection = store
            .client
            .database(&store.agents.namespace().db)
            .collection::<Document>(cma_core_store::operation_claims::OPERATIONS);
        if let Err(error) = collection.insert_one(claim_doc).session(session).await {
            if !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) && is_duplicate_key(&error)
            {
                return Err(CommandLedgerError::Conflict.into());
            }
            return Err(error.into());
        }
        return Ok(false);
    }
    match operation_claim {
        Some(op_claim) => op_claim.apply_sequential(store, session).await,
        None => Ok(false),
    }
}
