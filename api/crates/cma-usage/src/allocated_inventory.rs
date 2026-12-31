//! Keep the inventory cursor in the same transaction as each baseline checkpoint.

use crate::{
    allocated_inventory_rules::{
        inventory_admission, inventory_advance, inventory_candidate, inventory_page_limit,
        inventory_write, InventoryAdmission, InventoryCandidate, InventoryFields,
        InventoryPosition, InventoryWriteKind,
    },
    allocated_project::{ProjectError, ProjectionTransaction, PROJECTION_ATTEMPTS, STREAMS},
    allocated_project_rules::{projection_body_retry, projection_delay, projection_finish},
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use std::time::Duration;

pub const INVENTORY: &str = "sandbox_usage_inventory_v1";

pub struct InventoryRequest<'a> {
    pub namespace: &'a str,
    pub issuer: &'a str,
    pub at: &'a str,
    pub limit: usize,
}

#[async_trait::async_trait]
pub trait InventoryCheckpoint: Sync {
    type Error: Send;

    fn sandboxes(&self) -> &Collection<Document>;
    async fn checkpoint(
        &self,
        session: &mut ClientSession,
        id: &str,
        at: &str,
    ) -> Result<(), ProjectError<Self::Error>>;
}

// formal: core — Validate the requested page and use the existing MongoDB transaction hooks and retry rules. | allocated_inventory_rules::inventory_page_limit
pub async fn baseline<T: ProjectionTransaction>(
    io: &T,
    source: &impl InventoryCheckpoint<Error = T::FenceError>,
    request: &InventoryRequest<'_>,
) -> Result<(), ProjectError<T::FenceError>> {
    use ProjectError::{Conflict, Corrupt, Driver};

    let limit = inventory_page_limit(request.limit).ok_or(Corrupt)?;
    for attempt in 0..PROJECTION_ATTEMPTS {
        if let Some(delay) = projection_delay(attempt) {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let mut session = io.client().start_session().await.map_err(Driver)?;
        io.start(&mut session).await.map_err(Driver)?;
        if let Err(error) = baseline_in(io, source, &mut session, request, limit).await {
            io.abort(&mut session).await;
            if let Driver(error) = &error {
                let (transient, duplicate) = io.retry_flags(error);
                if projection_body_retry(transient, duplicate) {
                    continue;
                }
            }
            return Err(error);
        }
        if let Some(result) = projection_finish(io.commit(&mut session).await, true) {
            return result.map(|_| ()).map_err(Driver);
        }
    }
    Err(Conflict)
}

// formal: core — MongoDB supplies the original completed or resumable inventory row and the actual retained stream after each checkpoint. | allocated_inventory_rules::inventory_admission
async fn baseline_in<T: ProjectionTransaction>(
    io: &T,
    source: &impl InventoryCheckpoint<Error = T::FenceError>,
    session: &mut ClientSession,
    request: &InventoryRequest<'_>,
    limit: usize,
) -> Result<(), ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};

    let rows = io.collection(INVENTORY);
    let saved = rows
        .find_one(doc! {"_id":request.namespace})
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    let existing = saved.is_some();
    let mut scan = saved.unwrap_or_else(|| {
        doc! {
            "_id":request.namespace,"document_schema_version":1_i64,
            "owner_issuer":request.issuer,"started_at":request.at,
            "after":"","registered":0_i64,"owner_kind_unresolved":0_i64,"complete":false,
        }
    });
    let outcome = inventory_admission(
        &InventoryFields {
            version: scan.get_i64("document_schema_version").ok(),
            issuer: scan.get_str("owner_issuer").ok(),
            registered: scan.get_i64("registered").ok(),
            unresolved: scan.get_i64("owner_kind_unresolved").ok(),
            complete: scan.get_bool("complete").ok(),
            after: scan.get_str("after").ok(),
        },
        request.issuer,
    );
    let (mut after, mut registered) = match outcome {
        InventoryAdmission::Resume(position) => (position.after.to_owned(), position.registered),
        InventoryAdmission::Finished => return Ok(()),
        InventoryAdmission::Corrupt => return Err(Corrupt),
    };
    let mut completed_at = None;
    for _ in 0..limit {
        let observed = source
            .sandboxes()
            .find_one(doc! {"_id":{"$gt":&after}})
            .sort(doc! {"_id":1})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let parent = match inventory_candidate(observed, request.at) {
            InventoryCandidate::Checkpoint(parent) => parent,
            InventoryCandidate::Complete(at) => {
                completed_at = Some(at);
                break;
            }
        };
        let id = parent.get_str("_id").map_err(|_| Corrupt)?;
        source.checkpoint(session, id, request.at).await?;
        // This check and the cursor write share the checkpoint's transaction.
        let retained = io
            .collection(STREAMS)
            .find_one(doc! {"namespace":request.namespace,"sandbox_id":id})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let next = inventory_advance(registered, id, retained.is_some()).ok_or(Corrupt)?;
        after = next.after.to_owned();
        registered = next.registered;
    }
    let write = inventory_write(
        existing,
        &InventoryPosition {
            after: &after,
            registered,
        },
        completed_at,
    );
    if let Some(at) = write.completed_at {
        scan.insert("complete", true);
        scan.insert("completed_at", at);
    }
    scan.insert("after", write.after);
    scan.insert("registered", write.registered);
    scan.insert("owner_kind_unresolved", write.unresolved);
    match write.kind {
        InventoryWriteKind::Replace => {
            rows.replace_one(doc! {"_id":request.namespace}, scan)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
        InventoryWriteKind::Insert => {
            rows.insert_one(scan)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
    }
    Ok(())
}
