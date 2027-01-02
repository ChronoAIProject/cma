//! The durable target snapshot shared by prepared-buffer workers.

use mongodb::{
    bson::{self, doc, Document},
    ClientSession, Collection,
};
use serde::Serialize;

use crate::warm_pool::WarmPoolLane;

use crate::pools_store::pool_bson_fields::read_i64;
use crate::prepared_target_document_id;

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
    // formal: blocked — Test the named lane's exact persisted target snapshot. | MongoDB read and BSON equality | Match both actual integer fields, the exact kind and the whole present BSON plan. | prepared_target_snapshot_keeps_the_exact_document_and_session
    pub async fn is_current(
        &self,
        reservations: &Collection<Document>,
    ) -> mongodb::error::Result<bool> {
        let observed = reservations.find_one(doc! { "_id": self.id }).await?;
        Ok(observed.is_some_and(|row| {
            row.get_str("_id").ok() == Some(self.id)
                && row.get_str("kind").ok() == Some("target")
                && read_i64(&self.fields, "target")
                    .is_ok_and(|target| read_i64(&row, "target") == Ok(target))
                && read_i64(&self.fields, "document_schema_version")
                    .is_ok_and(|schema| read_i64(&row, "document_schema_version") == Ok(schema))
                && self
                    .fields
                    .get("plan")
                    .is_some_and(|plan| row.get("plan") == Some(plan))
        }))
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
