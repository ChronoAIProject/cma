//! Require a server-confirmed snapshot without manufacturing one on an ordinary session.
use super::{
    corrupt, preview_budget::PreviewBudget, read_observation::ReadPort, TransactionLogError,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document, RawDocumentBuf, Timestamp},
    ClientSession, Database,
};

#[doc(hidden)]
#[path = "snapshot_rules.rs"]
pub mod rules;

// formal: core — Preserve the server-confirmed snapshot and exact one-row cursor shape. | BSON and MongoDB | Execute the single batch of snapshot_find on the caller's session and select the row with snapshot_row. | agent_log_segments::snapshot::rules::snapshot_cursor
pub async fn agent_budgeted<P: ReadPort>(
    database: &Database,
    collection: &str,
    agent_id: &str,
    session: &mut ClientSession,
    mut budget: Option<&mut PreviewBudget<P>>,
) -> Result<(Document, Timestamp), TransactionLogError> {
    // runCommand does not inherit the collection's majority concern. Leave the
    // concern absent so only an actual snapshot session adds snapshot isolation.
    // Forcing snapshot concern here also populates snapshot_time on ordinary
    // sessions, whose later reads are not automatically pinned by the driver.
    let plan = rules::snapshot_find(collection, agent_id, budget.as_ref());
    let mut command = doc! {
        "find": plan.collection,
        "filter": {(plan.identity.0): plan.identity.1},
        "limit": plan.limit,
        "singleBatch": plan.single_batch,
    };
    if let Some((field, budget)) = plan.projection {
        command.insert(field, budget.projection()?);
    }
    let response = database
        .run_command(command)
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let cursor = response.get_document("cursor").map_err(|_| pending())?;
    let at = cursor
        .get_timestamp("atClusterTime")
        .map_err(|_| pending())?;
    if !rules::snapshot_cursor(
        session
            .snapshot_time()
            .map(|time| (time.time, time.increment)),
        (at.time, at.increment),
        cursor.get_i64("id").ok(),
    ) {
        return Err(pending());
    }
    let batch = cursor.get_array("firstBatch").map_err(|_| pending())?;
    let selected = rules::snapshot_row(batch).ok_or_else(corrupt)?;
    let mut row = selected.as_document().ok_or_else(pending)?.clone();
    if let Some(budget) = budget.as_mut() {
        let raw = RawDocumentBuf::try_from(&row).map_err(|_| corrupt())?;
        row = Document::try_from(budget.unpack(raw)?).map_err(|_| corrupt())?;
    }
    Ok((row, at))
}

// formal: no decision — Return the existing snapshot-pending error.
fn pending() -> TransactionLogError {
    SandboxStoreError::Unavailable(
        "certified Agent log capture is not available in this source context".into(),
    )
    .into()
}
