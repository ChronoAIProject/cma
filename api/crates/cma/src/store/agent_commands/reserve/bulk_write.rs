//! Collapse reservation writes across distinct collections into one ordered
//! MongoDB 8.0 `bulkWrite` RTT with clean sequential fallback on older servers.
use std::sync::Arc;

use layer2_core::sandbox::agent_io::{
    current_outer_operation_completion, CommandLedgerError, CommandReservation,
    OuterOperationCompletion,
};
use mongodb::bson::{doc, Document};
use mongodb::error::{Error, ErrorKind, PartialBulkWriteResult, WriteFailure};
use mongodb::options::{InsertOneModel, UpdateOneModel, WriteModel};
use mongodb::results::VerboseBulkWriteResult;
use mongodb::{ClientSession, Namespace};

use super::super::super::member_write_diagnostics::driver_code;
use super::super::super::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::super::ApplyError;
use super::fences::{log_fence_refusal, require_admission_fence};

const COMMAND_NOT_FOUND: i32 = 59;

pub(super) enum OrderWrite {
    Update { previous_order: i64, order: i64 },
    Insert,
}

pub(super) struct ReservationWrites<'a> {
    pub(super) agent_id: &'a str,
    pub(super) agent_fence: Document,
    pub(super) parent_fence: Option<Document>,
    pub(super) order_write: OrderWrite,
    pub(super) audit_doc: Option<Document>,
    pub(super) command_doc: Document,
    pub(super) request: &'a CommandReservation,
    pub(super) agent_revision: u64,
    pub(super) parent_revision: u64,
}

#[derive(Clone, Copy)]
struct FencedUpdate {
    index: usize,
    condition: &'static str,
}

struct OperationClaimWrite {
    completion: Arc<OuterOperationCompletion>,
    filter: Document,
    update: Document,
}

fn active_operation_claim(writes: &ReservationWrites<'_>) -> Option<OperationClaimWrite> {
    if writes.command_doc.get_str("status").ok() == Some(super::super::records::PENDING_STARTUP) {
        return None;
    }
    let completion = current_outer_operation_completion(&writes.request.key_sha256)?;
    let (filter, update) = crate::store::operation::completion_update(
        completion.claim(),
        completion.outcome().to_vec(),
    )
    .ok()?;
    Some(OperationClaimWrite {
        completion,
        filter,
        update,
    })
}

pub(super) async fn commit_writes(
    store: &MongoSandboxStore,
    writes: ReservationWrites<'_>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let operation_claim = active_operation_claim(&writes);
    if let Some(op_claim) = &operation_claim {
        op_claim.completion.reset_attempt();
    }
    let (models, fenced_updates, insert_indices, op_claim_index) =
        build_models(store, &writes, operation_claim.as_ref());
    match store
        .client
        .bulk_write(models)
        .ordered(true)
        .verbose_results()
        .session(&mut *session)
        .await
    {
        Ok(verbose) => {
            let op_sealed = verify_verbose(
                &verbose,
                &fenced_updates,
                &insert_indices,
                op_claim_index,
                &writes,
            )?;
            if let Some(op_claim) = operation_claim.as_ref().filter(|_| op_sealed) {
                op_claim.completion.mark_sealed();
            }
            Ok(())
        }
        Err(error) if is_bulk_write_unsupported(&error) => {
            let op_sealed =
                apply_sequential(store, writes, operation_claim.as_ref(), session).await?;
            if let Some(op_claim) = operation_claim.as_ref().filter(|_| op_sealed) {
                op_claim.completion.mark_sealed();
            }
            Ok(())
        }
        Err(error) => Err(map_bulk_error(error, &fenced_updates, &writes)),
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
    let mut models = Vec::with_capacity(6);
    let mut fenced_updates = Vec::with_capacity(3);
    let mut insert_indices = Vec::with_capacity(3);

    fenced_updates.push(FencedUpdate {
        index: models.len(),
        condition: "agent_write_fence",
    });
    models.push(
        UpdateOneModel::builder()
            .namespace(store.agents.namespace())
            .filter(writes.agent_fence.clone())
            .update(doc! { "$inc": { "agent_command_admission_fence": 1_i64 } })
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
        OrderWrite::Insert => {
            insert_indices.push(models.len());
            models.push(
                InsertOneModel::builder()
                    .namespace(store.agent_command_orders.namespace())
                    .document(doc! {
                        "_id": writes.agent_id,
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "last_order": 1_i64,
                    })
                    .build()
                    .into(),
            );
        }
    }

    if let Some(audit_doc) = &writes.audit_doc {
        insert_indices.push(models.len());
        models.push(
            InsertOneModel::builder()
                .namespace(store.command_authorization_audits.namespace())
                .document(audit_doc.clone())
                .build()
                .into(),
        );
    }

    insert_indices.push(models.len());
    models.push(
        InsertOneModel::builder()
            .namespace(store.agent_commands.namespace())
            .document(writes.command_doc.clone())
            .build()
            .into(),
    );

    let op_claim_index = operation_claim.map(|op_claim| {
        let index = models.len();
        models.push(
            UpdateOneModel::builder()
                .namespace(Namespace::new(
                    &store.agents.namespace().db,
                    crate::store::operation::OPERATIONS,
                ))
                .filter(op_claim.filter.clone())
                .update(op_claim.update.clone())
                .build()
                .into(),
        );
        index
    });

    (models, fenced_updates, insert_indices, op_claim_index)
}

fn verify_verbose(
    verbose: &VerboseBulkWriteResult,
    fenced_updates: &[FencedUpdate],
    insert_indices: &[usize],
    op_claim_index: Option<usize>,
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
    let op_sealed = op_claim_index.is_some_and(|index| {
        verbose
            .update_results
            .get(&index)
            .is_some_and(|result| result.matched_count == 1)
    });
    Ok(op_sealed)
}

fn map_bulk_error(
    mut error: Error,
    fenced_updates: &[FencedUpdate],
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
    let result = store
        .agents
        .update_one(
            writes.agent_fence,
            doc! { "$inc": { "agent_command_admission_fence": 1_i64 } },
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
        OrderWrite::Insert => {
            store
                .agent_command_orders
                .insert_one(doc! {
                    "_id": writes.agent_id,
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "last_order": 1_i64,
                })
                .session(&mut *session)
                .await?;
        }
    }
    if let Some(audit_doc) = writes.audit_doc {
        store
            .command_authorization_audits
            .insert_one(audit_doc)
            .session(&mut *session)
            .await?;
    }
    store
        .agent_commands
        .insert_one(writes.command_doc)
        .session(&mut *session)
        .await?;
    let mut op_sealed = false;
    if let Some(op_claim) = operation_claim {
        let result = store
            .client
            .database(&store.agents.namespace().db)
            .collection::<Document>(crate::store::operation::OPERATIONS)
            .update_one(op_claim.filter.clone(), op_claim.update.clone())
            .session(session)
            .await?;
        op_sealed = result.matched_count == 1;
    }
    Ok(op_sealed)
}
