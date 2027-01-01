//! The durable target snapshot shared by prepared-buffer workers.

use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Collection,
};
use serde::Serialize;

use crate::warm_pool::WarmPoolLane;

/// The stable target row for one lane in the prepared reservations collection.
// formal: no decision — Project either lane tag to its distinct stored target ID.
pub fn prepared_target_document_id(lane: WarmPoolLane) -> &'static str {
    match lane {
        WarmPoolLane::Agent => "target",
        WarmPoolLane::Machine => "machine-target",
    }
}

/// The exact fields compared on the fast read and stored by a fenced write.
pub struct PreparedTargetSnapshot {
    id: &'static str,
    fields: Document,
}

impl PreparedTargetSnapshot {
    // formal: blocked — Preserve the prepared target BSON fields and their encoding. | Serde, BSON and MongoDB | Encode the supplied optional plan with the actual target count and schema. | prepared_target_snapshot_keeps_the_exact_document_and_session
    pub fn new<Plan: Serialize>(
        lane: WarmPoolLane,
        target: i32,
        plan: &Option<Plan>,
        schema_version: i64,
    ) -> Result<Self, bson::error::Error> {
        let plan = bson::serialize_to_bson(plan)?;
        Ok(Self {
            id: prepared_target_document_id(lane),
            fields: doc! {
                "kind": "target",
                "target": target,
                "plan": plan,
                "document_schema_version": schema_version,
            },
        })
    }

    /// Check whether this exact snapshot already exists before opening a transaction.
    // formal: blocked — Test the named lane's exact persisted target snapshot. | MongoDB read and BSON equality | All four original fields and the stable target ID are part of the filter. | prepared_target_snapshot_keeps_the_exact_document_and_session
    pub async fn is_current(
        &self,
        reservations: &Collection<Document>,
    ) -> mongodb::error::Result<bool> {
        let mut matched = self.fields.clone();
        matched.insert("_id", self.id);
        Ok(reservations.find_one(matched).await?.is_some())
    }

    /// Publish after the caller has fenced its captured release and selected lane.
    // formal: blocked — Update the same stored target and increment its fence in the supplied session. | MongoDB session and BSON | Match the stable target ID and keep the original upsert, exact fields and signed fence increment. | prepared_target_snapshot_keeps_the_exact_document_and_session
    pub async fn write_in_session(
        &self,
        reservations: &Collection<Document>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<()> {
        reservations
            .update_one(
                doc! { "_id": self.id },
                doc! { "$inc": { "fence": 1_i64 }, "$set": &self.fields },
            )
            .upsert(true)
            .session(session)
            .await?;
        Ok(())
    }
}
