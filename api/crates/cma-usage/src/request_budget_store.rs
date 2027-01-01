//! Atomic request budget charging on MongoDB's authoritative clock.

use std::time::Duration;

use cma_kit_mongo::transactions::is_duplicate_key;
use cma_types::StoreError;
use mongodb::{
    bson::{doc, oid::ObjectId, Bson, Document},
    error::{Error, ErrorKind, WriteFailure},
    options::ReturnDocument,
    Collection,
};

use crate::request_budget_charge::{request_budget_charge, request_budget_mode, RequestBudgetMode};
use crate::request_budget_outcome::{
    request_budget_confirmed, request_budget_write, RequestBudgetWrite,
};
use crate::request_budget_wait::request_budget_wait;

pub const COLLECTION: &str = "request_rate_limits";

// formal: core — Use the actual mode, configured rate and token charge before running the original MongoDB command. | request_budget_charge::request_budget_mode
pub async fn charge_requests(
    limits: &Collection<Document>,
    key: &str,
    mode: RequestBudgetMode,
    per_minute: u32,
    tokens: u32,
    fixture_clock_millis: Option<i64>,
    unavailable: fn(Error) -> StoreError,
) -> Result<Option<u64>, StoreError> {
    let (rate, burst, lifecycle, prepaid) = request_budget_mode(&mode, per_minute);
    // Start the original causal session before validating a prepaid charge.
    let mut session = if prepaid {
        Some(limits.client().start_session().await.map_err(unavailable)?)
    } else {
        None
    };
    let charge = request_budget_charge(rate, burst, tokens)
        .ok_or_else(|| StoreError::Malformed("invalid request budget charge".into()))?;
    let retention = if lifecycle {
        Bson::Int64(charge.retention_ms)
    } else {
        Bson::Int32(120_000)
    };
    let clock = fixture_clock_millis.map_or_else(
        || doc! { "$toLong": "$$NOW" },
        |millis| doc! { "$literal": millis },
    );
    let boundary = doc! { "$add": [clock.clone(), charge.tolerance_ms] };
    let eligible = doc! { "$lte": [{ "$ifNull": ["$tat", 0_i64] }, boundary.clone()] };
    let next_tat = doc! {
        "$add": [{ "$max": [{ "$ifNull": ["$tat", 0_i64] }, clock] }, charge.increment_ms]
    };
    let expires_at = doc! {
        "$max": [{ "$add": ["$$NOW", retention] }, { "$toDate": next_tat.clone() }]
    };
    let mut fields = doc! {
        "document_schema_version": { "$ifNull": ["$document_schema_version", 1_i32] },
        "tat": { "$cond": [eligible.clone(), next_tat, "$tat"] },
        "expires_at": { "$cond": [eligible.clone(), expires_at, "$expires_at"] },
    };
    let receipt = session.as_ref().map(|_| ObjectId::new());
    if let Some(id) = receipt {
        fields.insert(
            "last_prepaid_charge",
            doc! { "$cond": [eligible, id, "$last_prepaid_charge"] },
        );
    }

    for _ in 0..8 {
        let write = limits
            .find_one_and_update(doc! { "_id": key }, vec![doc! { "$set": fields.clone() }])
            .upsert(true)
            .return_document(ReturnDocument::Before)
            .projection(doc! { "_id": 0, "wait_ms": { "$max": [0_i64, {
                "$subtract": [{ "$ifNull": ["$tat", 0_i64] }, boundary.clone()]
            }] } });
        let result = match session.as_mut() {
            Some(session) => write.session(session).await,
            None => write.await,
        };
        let result = result.map_err(|error| {
            let duplicate = is_duplicate_key(&error);
            let concern = matches!(
                error.kind.as_ref(),
                ErrorKind::Write(WriteFailure::WriteConcernError(_))
            );
            (error, duplicate, concern)
        });
        match request_budget_write(result, receipt, session.is_some()) {
            RequestBudgetWrite::Admit => return Ok(None),
            RequestBudgetWrite::ReadWait(row) => return retry_wait(&row),
            RequestBudgetWrite::Retry => continue,
            RequestBudgetWrite::Confirm { error, receipt } => {
                let Some(session) = session.as_mut() else {
                    return Err(unavailable(error));
                };
                let readback = limits
                    .find_one(doc! {"_id": key, "last_prepaid_charge": receipt})
                    .projection(doc! {"_id": 1})
                    .max_time(Duration::from_millis(500))
                    .session(session)
                    .await;
                if request_budget_confirmed(readback) {
                    tracing::info!(
                        reason = "write_concern_confirmed",
                        "shared request budget confirmed"
                    );
                    return Ok(None);
                }
                return Err(unavailable(error));
            }
            RequestBudgetWrite::Refuse(error) => return Err(unavailable(error)),
        }
    }
    tracing::warn!(
        reason = "insert_contention",
        "shared request budget unavailable"
    );
    Err(StoreError::Unavailable("request budget contention".into()))
}

// formal: core — Use the actual signed MongoDB wait to compute the public delay. | request_budget_wait::request_budget_wait
fn retry_wait(row: &Document) -> Result<Option<u64>, StoreError> {
    let wait = row
        .get_i64("wait_ms")
        .or_else(|_| row.get_i32("wait_ms").map(i64::from))
        .map_err(|_| {
            tracing::warn!(reason = "invalid_wait", "shared request budget unavailable");
            StoreError::Malformed("invalid request budget".into())
        })?;
    Ok(request_budget_wait(wait))
}
