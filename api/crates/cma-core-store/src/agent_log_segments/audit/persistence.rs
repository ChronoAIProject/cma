//! Each evidence batch and its durable progress cursor commit together.
use super::progress_rules::write_lease;
use super::rules::{batch_push, promotion_step, BatchPush, PromotionStep};
use super::*;
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::agent_log_segments::evidence::{identity, read_evidence, Evidence};
pub use crate::agent_log_storage::require_complete_audit_batch as require_complete_batch;
use crate::agent_log_storage::write_audit_evidence;
use futures_util::TryStreamExt;
use std::collections::BTreeMap;

pub const MAX_ROWS: usize = super::rules::AUDIT_ROWS;

#[derive(Default)]
pub struct Batch {
    rows: BTreeMap<String, Document>,
    bytes: usize,
}
impl Batch {
    // formal: core — Add or replace one evidence row within the row and byte limits. | BSON | Measure both encoded rows, keep a full batch unchanged and refuse a row that no batch can hold. | agent_log_segments::audit::rules::batch_push
    pub fn push(&mut self, row: &Document) -> Result<bool, SandboxStoreError> {
        let id = row.get_str("_id").map_err(|_| corrupt())?;
        let size = bson::serialize_to_vec(row).map_err(|_| corrupt())?.len();
        let previous = self
            .rows
            .get(id)
            .map(bson::serialize_to_vec)
            .transpose()
            .map_err(|_| corrupt())?
            .map(|row| row.len());
        match batch_push(self.rows.len(), self.bytes, previous, size) {
            BatchPush::Refused => Err(corrupt()),
            BatchPush::Full => Ok(false),
            BatchPush::Admitted(bytes) => {
                self.rows.insert(id.into(), row.clone());
                self.bytes = bytes;
                Ok(true)
            }
        }
    }
    // formal: no decision — Find an open row by its stored identity.
    pub(super) fn get(&self, key: &str) -> Option<&Document> {
        self.rows.get(key)
    }
}

// formal: core — Write the fenced progress and its evidence batch in one transaction. | MongoDB transaction and BSON | Replace the exact live progress row first, then submit the ordered batch, and abort on any refusal. | agent_log_segments::audit::progress_rules::write_lease
pub async fn write(
    client: &Client,
    database: &Database,
    progress: &mut Progress,
    batch: &Batch,
    transaction: &impl PrepareTransaction,
) -> Result<(), SandboxStoreError> {
    let at = now();
    let mut next = progress.clone();
    let lease = write_lease(next.running(), next.step, at).ok_or_else(corrupt)?;
    next.step = lease.step;
    next.expires_at_ms = lease.expires;
    let row = next.document()?;
    let mut session = client.start_session().await.map_err(unavailable)?;
    transaction.start(&mut session).await.map_err(unavailable)?;
    let result = async {
        // Write the fence first. A replacement holder, cancellation, or competing
        // batch conflicts before any evidence can commit under stale authority.
        let fence = collection(database, AUDITS)
            .replace_one(progress.filter(at), row)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        if !exactly_one_match(fence.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        if !batch.rows.is_empty() {
            // One bounded update command preserves the same transaction/fence
            // while avoiding a network round trip for each evidence row. Use
            // the collection update protocol, which does not raise the server
            // version floor to the newer cross-namespace bulkWrite command.
            let updates: Vec<_> = batch
                .rows
                .iter()
                .map(|(id, row)| {
                    doc! {"q":{"_id":id},"u":row.clone(),"upsert":true,"multi":false}
                })
                .collect();
            let reply = write_audit_evidence(database, updates, &mut session)
                .await
                .map_err(unavailable)?;
            require_complete_batch(&reply, batch.rows.len())?;
        }
        Ok(())
    }
    .await;
    if let Err(error) = result {
        transaction.abort(&mut session).await;
        return Err(error);
    }
    commit(transaction, &mut session).await?;
    *progress = next;
    Ok(())
}

// formal: core — Promote batches until the validated unit is exhausted. | MongoDB driver | Stop at the first refusal and leave the durable cursor for a resume. | agent_log_segments::audit::rules::promotion_step
pub(super) async fn promote(
    client: &Client,
    database: &Database,
    progress: &mut Progress,
    transaction: &impl PrepareTransaction,
) -> Result<(), SandboxStoreError> {
    loop {
        if promote_batch(client, database, progress, transaction).await? {
            return Ok(());
        }
    }
}

/// True means the validated unit has been fully promoted. A crash after any
/// successful batch resumes after the cursor without repeating source folding.
// formal: core — Copy one bounded page of staged evidence into the audited generation. | MongoDB driver and BSON | Validate each staged row, write the page with its cursor, and advance the checked prefix only with the last page. | agent_log_segments::audit::rules::promotion_step
pub async fn promote_batch(
    client: &Client,
    database: &Database,
    progress: &mut Progress,
    transaction: &impl PrepareTransaction,
) -> Result<bool, SandboxStoreError> {
    let Some(Stage::Promoting {
        generation,
        completed,
        tail,
        cursor,
    }) = progress.stage.clone()
    else {
        return Err(corrupt());
    };
    let staged = progress.head(&generation);
    let target = progress.head(&progress.result_generation);
    let mut filter = doc! {"agent_id":&progress.agent_id,"incarnation":&progress.incarnation,"evidence_generation":&generation};
    if let Some(cursor) = cursor {
        filter.insert("_id", doc! {"$gt":cursor});
    }
    let evidence = collection(database, EVIDENCE);
    let mut cursor = evidence
        .find(filter)
        .sort(doc! {"_id":1})
        .limit(MAX_ROWS as i64 + 1)
        // Include the lookahead in the same bounded reply. Otherwise every
        // full promotion page needs another getMore for its single extra row.
        .batch_size(MAX_ROWS as u32 + 1)
        .await
        .map_err(unavailable)?;
    let mut batch = Batch::default();
    let mut through = None;
    let mut exhausted = true;
    while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
        let source: Evidence =
            bson::deserialize_from_document(row.clone()).map_err(|_| corrupt())?;
        read_evidence(&staged, &source.kind, &source.entity_key, row)?;
        let source_id = source.id.clone();
        let mut output = source;
        output.id = identity(&target, &output.kind, &output.entity_key);
        output.evidence_generation = target.evidence_generation.clone();
        let row = bson::serialize_to_document(&output).map_err(|_| corrupt())?;
        if !batch.push(&row)? {
            exhausted = false;
            break;
        }
        through = Some(source_id);
    }
    let step = promotion_step(exhausted, tail);
    match step {
        PromotionStep::Continue => {
            if let Some(Stage::Promoting { cursor, .. }) = progress.stage.as_mut() {
                *cursor = through;
            }
        }
        PromotionStep::Release | PromotionStep::Complete => {
            progress.completed = *completed;
            progress.stage = None;
        }
    }
    if matches!(step, PromotionStep::Complete) {
        progress.status = "complete".into();
    }
    write(client, database, progress, &batch, transaction).await?;
    if matches!(step, PromotionStep::Release) {
        // Release this unit's lease. The next invocation captures the next unit.
        release(client, database, progress, transaction).await?;
    }
    Ok(exhausted)
}

// formal: core — End this unit's lease under its own fence. | MongoDB transaction and BSON | Replace the exact live progress row, and abort when it no longer matches. | agent_access_requests::worker_rules::exactly_one_match
async fn release(
    client: &Client,
    database: &Database,
    progress: &mut Progress,
    transaction: &impl PrepareTransaction,
) -> Result<(), SandboxStoreError> {
    let at = now();
    let mut next = progress.clone();
    let lease = write_lease(false, next.step, at).ok_or_else(corrupt)?;
    next.expires_at_ms = lease.expires;
    next.step = lease.step;
    let mut session = client.start_session().await.map_err(unavailable)?;
    transaction.start(&mut session).await.map_err(unavailable)?;
    let result = collection(database, AUDITS)
        .replace_one(progress.filter(at), next.document()?)
        .session(&mut session)
        .await;
    match result {
        Ok(result) if exactly_one_match(result.matched_count) => {
            commit(transaction, &mut session).await?;
            *progress = next;
            Ok(())
        }
        Ok(_) => {
            transaction.abort(&mut session).await;
            Err(SandboxStoreError::Conflict)
        }
        Err(error) => {
            transaction.abort(&mut session).await;
            Err(unavailable(error))
        }
    }
}
