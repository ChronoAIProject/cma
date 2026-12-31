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

// formal: core — Accept only a server-confirmed snapshot with a closed cursor. | BSON and MongoDB | Run the planned read on the caller's session, compare both snapshot times, then take the one row. The read and the row name their own rules. | agent_log_segments::snapshot::rules::snapshot_cursor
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
    let command = find_command(collection, agent_id, budget.as_deref())?;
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
    let mut row = selected_row(cursor)?;
    if let Some(budget) = budget.as_mut() {
        let raw = RawDocumentBuf::try_from(&row).map_err(|_| corrupt())?;
        row = Document::try_from(budget.unpack(raw)?).map_err(|_| corrupt())?;
    }
    Ok((row, at))
}

// formal: core — Encode the exact single-batch read of one Agent. | BSON | Use the planned collection, identity and limit and project the preview envelope only for a budgeted read. | agent_log_segments::snapshot::rules::snapshot_find
fn find_command<P: ReadPort>(
    collection: &str,
    agent_id: &str,
    budget: Option<&PreviewBudget<P>>,
) -> Result<Document, TransactionLogError> {
    let plan = rules::snapshot_find(collection, agent_id, budget);
    let mut command = doc! {
        "find": plan.collection,
        "filter": {(plan.identity.0): plan.identity.1},
        "limit": plan.limit,
        "singleBatch": plan.single_batch,
    };
    if let Some((field, budget)) = plan.projection {
        command.insert(field, budget.projection()?);
    }
    Ok(command)
}

// formal: core — Take the one row of the returned batch. | BSON | Report another number of rows as corrupt and a value that is no document as pending. | agent_log_segments::snapshot::rules::snapshot_row
fn selected_row(cursor: &Document) -> Result<Document, TransactionLogError> {
    let batch = cursor.get_array("firstBatch").map_err(|_| pending())?;
    let selected = rules::snapshot_row(batch).ok_or_else(corrupt)?;
    Ok(selected.as_document().ok_or_else(pending)?.clone())
}

// formal: no decision — Return the existing snapshot-pending error.
fn pending() -> TransactionLogError {
    SandboxStoreError::Unavailable(
        "certified Agent log capture is not available in this source context".into(),
    )
    .into()
}
