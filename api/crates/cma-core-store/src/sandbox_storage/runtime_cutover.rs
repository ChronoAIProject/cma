//! Record once per deployment that every retained Sandbox has a provider route.

use std::time::Duration;

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::Sandbox;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    options::Hint,
};

use super::runtime_selection::{RetainedRoutes, RouteHost, COLLECTION, VERIFY_LIMIT};
use super::sandbox_records::read_sandbox;

pub mod rules;
use rules::{
    cutover_step, receipt_reply, retained_row, CutoverStep, ReceiptReply, ReceiptWrite, RetainedRow,
};

// formal: core — Finish at an existing receipt, and walk the retained rows only when there is one. | sandbox_storage::runtime_cutover::rules::cutover_step
pub async fn prepare_native_cutover<Host: RouteHost>(
    routes: &RetainedRoutes<'_, Host>,
) -> Result<(), String> {
    let initialized = routes.initialized().await?;
    if cutover_step(initialized, None) == CutoverStep::Finished {
        return Ok(());
    }
    let retained = routes
        .sandboxes
        .find_one(doc! {})
        .hint(Hint::Name("_id_".into()))
        .projection(doc! {"_id": 1})
        .max_time(VERIFY_LIMIT)
        .await
        .map_err(|error| routes.startup_io(&error, "cannot verify first provider allocation"))?;
    if cutover_step(initialized, Some(retained.is_some())) == CutoverStep::Walk {
        routes.reconcile_rows(true, None).await?;
    }
    record_initialization(routes).await
}

// formal: core — Skip a held row, return a readable Sandbox and have any other row quarantined. | sandbox_storage::runtime_cutover::rules::retained_row
pub async fn retained_candidate<Host: RouteHost>(
    routes: &RetainedRoutes<'_, Host>,
    row: Document,
) -> Result<Option<Sandbox>, String> {
    match retained_row(
        (routes.schema.quarantined)(&row),
        read_sandbox(&row, routes.schema).ok(),
    ) {
        RetainedRow::Held => return Ok(None),
        RetainedRow::Ready(sandbox) => return Ok(Some(sandbox)),
        RetainedRow::Damaged => {}
    }
    let id = row
        .get("_id")
        .ok_or("retained Sandbox is missing its Mongo identity")?;
    let database = routes
        .sandboxes
        .client()
        .database(&routes.sandboxes.namespace().db);
    cma_service_migrations::effect(
        &database,
        doc! {"holdRetainedSandbox":{"collection":"sandboxes","id":id}},
        async { routes.host.quarantine(row).await.map_err(Error::custom) },
    )
    .await
    .map_err(|error| error.to_string())
}

// formal: core — Take an inserted receipt as final, confirm an unclear answer by reading, and return any other failure. | sandbox_storage::runtime_cutover::rules::receipt_reply
pub async fn record_initialization<Host: RouteHost>(
    routes: &RetainedRoutes<'_, Host>,
) -> Result<(), String> {
    let filter = routes.initialization_key();
    let update =
        doc! {"$setOnInsert":{"document_schema_version":1_i64,"deployment":routes.deployment}};
    cma_service_migrations::effect(
        &routes.rows.client().database(&routes.rows.namespace().db),
        doc! {"prepareRuntimeRouting":{"collection":COLLECTION,"filter":&filter,"update":&update}},
        async {
            let write = routes.rows.update_one(filter, update).upsert(true).await;
            let reply = match &write {
                Ok(result) => ReceiptWrite::Answered {
                    inserted: result.upserted_id.is_some(),
                },
                Err(error) => ReceiptWrite::Failed {
                    retryable: routes.host.observe(error, true),
                    duplicate: is_duplicate_key(error),
                },
            };
            let ambiguous = match (receipt_reply(reply), write) {
                (ReceiptReply::Recorded, _) => return Ok(()),
                (ReceiptReply::Refused, Err(error)) => return Err(error),
                (_, write) => write.err(),
            };
            routes.host.record(true);
            let confirmed = tokio::time::timeout(Duration::from_millis(500), async {
                while !routes.initialized().await? {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Ok::<(), String>(())
            })
            .await;
            match confirmed {
                Ok(Ok(())) => {
                    routes.host.record(false);
                    Ok(())
                }
                Ok(Err(reason)) => Err(Error::custom(reason)),
                Err(_) => Err(ambiguous
                    .unwrap_or_else(|| Error::custom("cannot record provider routing migration"))),
            }
        },
    )
    .await
    .map_err(|error| {
        tracing::warn!(%error, "provider routing migration marker write failed");
        error
            .get_custom::<String>()
            .cloned()
            .unwrap_or_else(|| "cannot record provider routing migration".into())
    })
}
