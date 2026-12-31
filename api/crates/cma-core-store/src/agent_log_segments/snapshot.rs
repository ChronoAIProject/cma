//! Require a server-confirmed snapshot without manufacturing one on an ordinary session.
use super::{
    corrupt, preview_budget::PreviewBudget, read_observation::ReadPort, TransactionLogError,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document, RawDocumentBuf, Timestamp},
    ClientSession, Database,
};

// formal: open — Preserve the server-confirmed snapshot and exact one-row cursor shape.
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
    let mut command = doc! {
        "find": collection,
        "filter": {"_id": agent_id},
        "limit": 1_i64,
        "singleBatch": true,
    };
    if let Some(budget) = &budget {
        command.insert("projection", budget.projection()?);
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
    if session.snapshot_time() != Some(at) || cursor.get_i64("id").map_err(|_| pending())? != 0 {
        return Err(pending());
    }
    let batch = cursor.get_array("firstBatch").map_err(|_| pending())?;
    if batch.len() != 1 {
        return Err(corrupt().into());
    }
    let mut row = batch[0].as_document().ok_or_else(pending)?.clone();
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
