//! The durable target snapshot shared by prepared-buffer workers.

use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession, Collection,
};
use serde::Serialize;

use crate::warm_pool::WarmPoolLane;

use crate::pools_store::pool_bson_fields::read_i64;
use crate::{
    prepared_target_document_id, qualify_prepared_target_readback, PreparedTargetCount,
    PreparedTargetReadback,
};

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
    // formal: blocked — Test the named lane's exact persisted target snapshot. | MongoDB read and BSON equality | qualify_prepared_target_readback checks the actual ID, kind, schema, exact target and whole present plan. | prepared_target_snapshot_keeps_the_exact_document_and_session
    pub async fn is_current(
        &self,
        reservations: &Collection<Document>,
    ) -> mongodb::error::Result<bool> {
        let observed = reservations.find_one(doc! { "_id": self.id }).await?;
        Ok(observed.is_some_and(|row| {
            let (Ok(expected), Ok(schema), Some(plan)) = (
                self.fields.get_i32("target"),
                read_i64(&self.fields, "document_schema_version"),
                self.fields.get("plan"),
            ) else {
                return false;
            };
            read_and_qualify_prepared_target(
                self.id,
                schema,
                plan,
                PreparedTargetCount::Exact(expected),
                &row,
            )
            .is_some()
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

/// Read the capacity from the target returned by the caller's fenced slot transaction.
// formal: blocked — Return the actual positive stored capacity for this prepared slot. | MongoDB BSON | qualify_prepared_target_readback checks the lane ID, kind, schema and present whole plan. | prepared_target_snapshot_keeps_the_exact_document_and_session
pub fn prepared_slot_target_capacity(
    lane: WarmPoolLane,
    schema: i64,
    plan: &Bson,
    row: &Document,
) -> Option<u64> {
    read_and_qualify_prepared_target(
        prepared_target_document_id(lane),
        schema,
        plan,
        PreparedTargetCount::Capacity,
        row,
    )
    .map(|capacity| capacity as u64)
}

// formal: blocked — Compare the named scalar fields and the complete BSON plan from one stored row. | mongodb::bson::Document | qualify_prepared_target_readback checks the identity, schema and count in the selected mode. | prepared_target_snapshot_keeps_the_exact_document_and_session
fn read_and_qualify_prepared_target(
    id: &str,
    schema: i64,
    plan: &Bson,
    count: PreparedTargetCount,
    row: &Document,
) -> Option<i64> {
    let target = match count {
        PreparedTargetCount::Exact(_) => read_i64(row, "target").ok(),
        PreparedTargetCount::Capacity => row.get_i32("target").ok().map(i64::from),
    };
    qualify_prepared_target_readback(
        id,
        schema,
        count,
        &PreparedTargetReadback {
            id: row.get_str("_id").ok(),
            kind: row.get_str("kind").ok(),
            target,
            schema: read_i64(row, "document_schema_version").ok(),
            same_bson_plan: row.get("plan") == Some(plan),
        },
    )
}
