//! Upgrade an existing selection without replacing an operator's explicit zero.
use super::{documents::decode_lane_release, MongoWarmPoolV2Store, WarmPoolV2StoreError};
use layer2_core::{
    warm_pool::WarmPoolLane, ActivityAction, ActivityOutcome, ActivityRecord, ActivityTarget,
    DetailKey, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

impl MongoWarmPoolV2Store {
    pub(crate) async fn seed_prepared_slots(
        &self,
        lane: WarmPoolLane,
        seed: u8,
    ) -> Result<(), WarmPoolV2StoreError> {
        self.run_snapshot_tx(|tx, _| {
            Box::pin(async move {
                let lane_row = self.lane_releases.find_one(doc! { "_id": lane.as_str() })
                    .session(&mut *tx).await?;
                let Some(raw) = lane_row else { return Ok(()) };
                let Some(id) = decode_lane_release(&raw)?.release.active_default_pool_id else { return Ok(()) };
                let seeded = self.targets.find_one_and_update(
                    doc! { "_id": id, "lane_machine": lane.is_machine(), "prepared_slots": mongodb::bson::Bson::Null },
                    doc! { "$set": { "prepared_slots": i64::from(seed) }, "$inc": { "revision": 1_i64 } },
                )
                .return_document(mongodb::options::ReturnDocument::After)
                .session(&mut *tx)
                .await?;
                if let Some(raw) = seeded {
                    let pool = super::documents::decode_target(&raw)?;
                    self.audit_selection(tx, &pool, None).await?;
                }
                Ok(())
            })
        }).await
    }

    pub(super) async fn audit_selection(
        &self,
        tx: &mut ClientSession,
        pool: &super::WarmPoolTargetDoc,
        subject: Option<&str>,
    ) -> Result<(), WarmPoolV2StoreError> {
        use crate::store::activity::{ActivityDoc, ACTIVITY};
        let mut record =
            ActivityRecord::new(ActivityAction::Configure, ActivityOutcome::Succeeded).on(
                ActivityTarget::Resource(format!("warm_pool:{}", pool.target.pool_id)),
            );
        record.actor = subject.map(SubjectId::new);
        record
            .detail
            .record(DetailKey::Runtime, pool.target.lane().as_str());
        record
            .detail
            .record(DetailKey::Revision, pool.revision.to_string());
        record.detail.record(
            DetailKey::Setting,
            format!(
                "target_replicas={},prepared_slots={}",
                pool.target.target_replicas,
                pool.prepared_slots.unwrap_or(0)
            ),
        );
        self.client
            .database(&self.targets.namespace().db)
            .collection::<ActivityDoc>(ACTIVITY)
            .insert_one(ActivityDoc::from_record(&record))
            .session(tx)
            .await?;
        Ok(())
    }

    pub(super) async fn inherited_prepared_slots(
        &self,
        tx: &mut ClientSession,
        id: Option<&str>,
    ) -> Result<Option<u8>, WarmPoolV2StoreError> {
        let Some(id) = id else { return Ok(Some(0)) };
        let raw: Document = self
            .targets
            .find_one(doc! {"_id":id})
            .projection(doc! {"prepared_slots":1})
            .session(tx)
            .await?
            .ok_or(WarmPoolV2StoreError::NotFound)?;
        super::documents::read_prepared_slots(&raw)
    }
}
