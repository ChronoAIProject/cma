//! Fence retained STOP evidence before a durable cancellation or pause.

use futures_util::future::BoxFuture;
use mongodb::{
    bson::{doc, Document},
    error::Error as MongoError,
    Client, ClientSession, Collection,
};

use crate::allocated_project_rules::projection_matched;
use crate::budget::{BudgetError, PlatformBudgetPolicy, PlatformPeriodLedger};
use crate::budget_stop_authority_rules::{
    budget_stop_enabled_policy, budget_stop_period_fence, budget_stop_receipt_commit,
    budget_stop_receipt_reason, budget_stop_settings_fence, BudgetStopPeriodFence,
    BudgetStopReceiptCommit, BudgetStopSettingsFence,
};
use crate::budget_transition_rules::{
    budget_transition_aborted_error, budget_transition_effect, BudgetTransitionCommit,
    BudgetTransitionEffect,
};

#[derive(Clone, Copy)]
pub struct PlatformStopStore<'a> {
    pub settings: &'a Collection<Document>,
    pub rows: &'a Collection<Document>,
    pub schema_version: i64,
}

pub struct PlatformStopTransaction<Backoff, Start, Commit, Abort> {
    pub backoff: Backoff,
    pub start: Start,
    pub commit: Commit,
    pub abort: Abort,
}

// formal: core — Require actual retained STOP evidence and fence both original revisions on the caller's MongoDB session. | budget_stop_authority_rules::budget_stop_settings_fence
pub async fn fence_platform_stop<E>(
    store: PlatformStopStore<'_>,
    session: &mut ClientSession,
    read_settings: impl AsyncFnOnce(
        &mut ClientSession,
    ) -> Result<Option<(Option<PlatformBudgetPolicy>, u64)>, E>,
    read_root: impl AsyncFnOnce(u64, &mut ClientSession) -> Result<Option<PlatformPeriodLedger>, E>,
    period_key: impl FnOnce(u64) -> String,
    budget_error: fn(BudgetError) -> E,
    driver_error: fn(MongoError) -> E,
) -> Result<bool, E> {
    let Some((platform, settings_revision)) =
        budget_stop_enabled_policy(read_settings(session).await?)
    else {
        return Ok(false);
    };
    let start = platform.period_bounds().map_err(budget_error)?.0;
    let root = read_root(start, session).await?;
    let (settings_revision, period_revision) = match budget_stop_settings_fence(
        root.as_ref()
            .map(|ledger| (ledger.closures.as_slice(), ledger.revision)),
        settings_revision,
    ) {
        BudgetStopSettingsFence::NoStop => return Ok(false),
        BudgetStopSettingsFence::Unavailable => return Err(budget_error(BudgetError::Unavailable)),
        BudgetStopSettingsFence::Write { settings, period } => (settings, period),
    };
    // Both writes conflict with a concurrent lift or policy change.
    let settings = store
        .settings
        .update_one(
            doc! {"_id": "platform", "document_schema_version": store.schema_version,
            "revision": settings_revision},
            doc! {"$inc": {"platform_stop_fence": 1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(driver_error)?;
    let period_revision = match budget_stop_period_fence(settings.matched_count, period_revision) {
        BudgetStopPeriodFence::NoStop => return Ok(false),
        BudgetStopPeriodFence::Unavailable => return Err(budget_error(BudgetError::Unavailable)),
        BudgetStopPeriodFence::Write(revision) => revision,
    };
    let period = store
        .rows
        .update_one(
            doc! {"_id": period_key(start), "record.revision": period_revision},
            doc! {"$inc": {"platform_stop_fence": 1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(driver_error)?;
    Ok(projection_matched(period.matched_count))
}

// formal: core — Use the actual authority fence result before inserting the exact original receipt reason. | budget_stop_authority_rules::budget_stop_receipt_reason
pub async fn write_platform_stop_receipt<E>(
    store: PlatformStopStore<'_>,
    key: &str,
    session: &mut ClientSession,
    fence: impl AsyncFnOnce(&mut ClientSession) -> Result<bool, E>,
    budget_error: fn(BudgetError) -> E,
    driver_error: fn(MongoError) -> E,
) -> Result<bool, E> {
    let Some(reason) = budget_stop_receipt_reason(fence(session).await?) else {
        return Ok(false);
    };
    let reason = mongodb::bson::serialize_to_bson(&reason)
        .map_err(|_| budget_error(BudgetError::Unavailable))?;
    store
        .rows
        .update_one(
            doc! {"_id": key},
            doc! {"$setOnInsert": {
                "document_schema_version": store.schema_version, "record": reason,
            }},
        )
        .upsert(true)
        .session(&mut *session)
        .await
        .map_err(driver_error)?;
    Ok(true)
}

// formal: core — Keep the receipt retry budget and use the proved commit disposition on the actual guarded transaction result. | budget_stop_authority_rules::budget_stop_receipt_commit
pub async fn record_platform_stop_receipt<C, E>(
    client: &Client,
    context: &C,
    key: &str,
    attempts: usize,
    mut transaction: PlatformStopTransaction<
        impl AsyncFnMut(usize),
        impl AsyncFnMut(&mut ClientSession) -> Result<(), MongoError>,
        impl AsyncFnMut(&mut ClientSession) -> BudgetTransitionCommit,
        impl AsyncFnMut(&mut ClientSession) -> Result<(), MongoError>,
    >,
    mut write: impl for<'a> FnMut(
        &'a C,
        &'a str,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, E>>,
    retry_flags: impl Fn(&E) -> Option<(bool, bool)>,
) -> Result<bool, BudgetError> {
    for attempt in 0..attempts {
        (transaction.backoff)(attempt).await;
        let mut session = client
            .start_session()
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        (transaction.start)(&mut session)
            .await
            .map_err(|_| BudgetError::Unavailable)?;
        let error = match budget_transition_effect(write(context, key, &mut session).await) {
            BudgetTransitionEffect::Commit => {
                match budget_stop_receipt_commit((transaction.commit)(&mut session).await) {
                    BudgetStopReceiptCommit::Recorded => return Ok(true),
                    BudgetStopReceiptCommit::Retry => continue,
                    BudgetStopReceiptCommit::Unavailable => return Err(BudgetError::Unavailable),
                }
            }
            BudgetTransitionEffect::AbortStale => None,
            BudgetTransitionEffect::AbortError(error) => Some(error),
        };
        if let Err(error) = (transaction.abort)(&mut session).await {
            tracing::warn!(event = "platform_stop_abort", error = %error,
                "could not confirm platform stop receipt abort");
        }
        let Some(error) = error else { return Ok(false) };
        let Some((transient, duplicate)) = retry_flags(&error) else {
            return Err(BudgetError::Unavailable);
        };
        budget_transition_aborted_error(transient, duplicate).ok_or(BudgetError::Unavailable)?;
    }
    Err(BudgetError::Unavailable)
}
