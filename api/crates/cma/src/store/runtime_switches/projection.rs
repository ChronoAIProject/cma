use cma_runtime_policy::Revision;
use layer2_core::{
    rfc3339_at,
    runtime_switches::{ChangeReceipt, RuntimeSwitchStore, SwitchFailure},
    ActivityAction, ActivityDetail, ActivityId, ActivityOutcome, ActivityRecord, ActivityTarget,
    DetailKey,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use uuid::Uuid;

use super::{schema, unavailable, MongoRuntimeSwitchStore};
use crate::store::activity::insert_runtime_switch_activity;

pub(crate) struct RuntimeSwitchActivityProjection {
    checkpoints: Collection<Document>,
}

impl RuntimeSwitchActivityProjection {
    pub(crate) fn new(store: &MongoRuntimeSwitchStore) -> Self {
        Self {
            checkpoints: super::super::durability::majority_collection(
                &store.database,
                schema::CHECKPOINTS,
            ),
        }
    }

    /// Every successful insert precedes its checkpoint. Competing workers can
    /// replay the same receipts, and the checkpoint can only move forward.
    pub(crate) async fn project_page(
        &self,
        store: &MongoRuntimeSwitchStore,
        epoch: Uuid,
    ) -> Result<usize, SwitchFailure> {
        let key = epoch.to_string();
        let filter = doc! {"_id": &key};
        let after = self
            .checkpoints
            .find_one(filter.clone())
            .await
            .map_err(|error| unavailable("activity_checkpoint_read", &error))?
            .map(|row| {
                row.get_i64("revision")
                    .ok()
                    .and_then(Revision::new)
                    .ok_or(SwitchFailure::Malformed)
            })
            .transpose()?
            .unwrap_or(Revision::ZERO);
        let changes = store.history(epoch, after, 50).await?;
        for change in &changes {
            let activity = activity(change);
            insert_runtime_switch_activity(&store.database, &activity, change.committed_at_ms)
                .await?;
            // Seed the progress row atomically. $max preserves a concurrent
            // worker's advancement if a batch overlaps or an ACK was lost.
            let update = doc! {"$max": {"revision": change.version.revision.get()}};
            match self
                .checkpoints
                .update_one(filter.clone(), update.clone())
                .upsert(true)
                .await
            {
                Ok(_) => {}
                Err(error) if cma_am_mongo_primitives::transactions::is_duplicate_key(&error) => {
                    let result = self
                        .checkpoints
                        .update_one(filter.clone(), update)
                        .await
                        .map_err(|error| unavailable("activity_checkpoint_retry", &error))?;
                    if result.matched_count != 1 {
                        return Err(SwitchFailure::Unavailable);
                    }
                }
                Err(error) => return Err(unavailable("activity_checkpoint_write", &error)),
            }
        }
        if let Some(last) = changes.last() {
            tracing::debug!(revision = %last.version.revision, count = changes.len(), "runtime switch audit projected to Activity");
        }
        Ok(changes.len())
    }
}

fn activity(change: &ChangeReceipt) -> ActivityRecord {
    let namespace = Uuid::from_u128(0x18199362_d2e3_482d_91dd_48fec5a479c3);
    let stable = Uuid::new_v5(&namespace, super::rows::operation_key(change.id).as_bytes());
    let committed_at = std::time::UNIX_EPOCH
        + std::time::Duration::from_millis(change.committed_at_ms.unsigned_abs());
    let mut detail = ActivityDetail::new();
    detail.record(DetailKey::Revision, change.version.revision.to_string());
    ActivityRecord {
        id: ActivityId(format!("act_{}", stable.simple())),
        at: rfc3339_at(committed_at),
        recorded_at: None,
        actor: Some(change.actor.clone()),
        action: ActivityAction::Configure,
        target: Some(ActivityTarget::Resource("platform_runtime_switches".into())),
        outcome: ActivityOutcome::Succeeded,
        detail,
    }
}
