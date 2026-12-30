//! MongoDB writes for the durable Agent log preparation slots.

use mongodb::{
    bson::{self, doc, Binary, DateTime, Document},
    options::ReturnDocument,
    results::UpdateResult,
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};

use super::AGENT_LOG_GATES;
use crate::agent_log_reader_rules::LEASE_MILLIS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub holder: String,
    pub fingerprint: Binary,
    pub fence: i64,
    pub expires_at: DateTime,
}

pub struct SlotClaim<'a> {
    pub gate: &'a str,
    pub revision: i64,
    pub admission_fence: i64,
    pub replaced_expiry: Option<DateTime>,
    pub slots: &'a [Slot],
    pub slot: &'a Slot,
}

#[derive(Debug)]
pub enum SlotWriteError {
    Encoding,
    Driver(mongodb::error::Error),
}

impl SlotClaim<'_> {
    /// Match the observed gate and cap the new or replaced slot with database time.
    // formal: blocked — Preserve the gate CAS, expiry guard and literal slot constants. | BSON | agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
    pub fn documents(&self) -> bson::error::Result<(Document, Vec<Document>)> {
        let mut conditions = vec![doc! { "$gt": [self.slot.expires_at, "$$NOW"] }];
        if let Some(expires_at) = self.replaced_expiry {
            conditions.push(doc! { "$lte": [expires_at, "$$NOW"] });
        }
        Ok((
            doc! {
                "_id": self.gate, "format_version": 1_i64, "revision": self.revision,
                "admission_fence": self.admission_fence, "$expr": { "$and": conditions },
            },
            vec![doc! { "$set": {
                "slots": bounded_slots(doc! { "$literal": bson::serialize_to_bson(self.slots)? }.into(), self.slot),
                "admission_fence": self.slot.fence,
            }}],
        ))
    }
}

/// Claim or replace a slot in the caller's session and return the new gate row.
// formal: blocked — Apply the original compare-and-swap and return the post-update record. | MongoDB driver | preparation_slots_bound_cross_replica_work_and_fence_reclaimed_holders
pub async fn write_claim(
    database: &Database,
    claim: SlotClaim<'_>,
    session: &mut ClientSession,
) -> Result<Option<Document>, SlotWriteError> {
    let collection = database.collection::<Document>(AGENT_LOG_GATES);
    let (filter, pipeline) = claim.documents().map_err(|_| SlotWriteError::Encoding)?;
    collection
        .find_one_and_update(filter, pipeline)
        .return_document(ReturnDocument::After)
        .session(session)
        .await
        .map_err(SlotWriteError::Driver)
}

/// Match the exact stored lease and retain its generation fence.
// formal: blocked — Preserve the three server-time and renewal guards. | BSON | agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
pub fn renewal_documents(
    gate: &str,
    current: &Slot,
    renewed: &Slot,
) -> bson::error::Result<(Document, Vec<Document>)> {
    Ok((
        doc! {
            "_id": gate, "format_version": 1_i64,
            "slots": { "$elemMatch": bson::serialize_to_document(current)? },
            "$expr": { "$and": [
                { "$gt": [current.expires_at, "$$NOW"] },
                { "$gte": [renewed.expires_at, current.expires_at] },
                { "$lte": [current.expires_at, { "$add": ["$$NOW", LEASE_MILLIS] }] }
            ]},
        },
        vec![doc! { "$set": { "slots": bounded_slots("$slots".into(), renewed) } }],
    ))
}

/// Renew the live lease in the caller's session and return the new gate row.
// formal: blocked — Renew the exact lease with its original server-time cap. | MongoDB driver | ahead_client_clock_cannot_extend_preparation_authority
pub async fn write_renewal(
    database: &Database,
    gate: &str,
    current: &Slot,
    renewed: &Slot,
    session: &mut ClientSession,
) -> Result<Option<Document>, SlotWriteError> {
    let collection = database.collection::<Document>(AGENT_LOG_GATES);
    let (filter, pipeline) =
        renewal_documents(gate, current, renewed).map_err(|_| SlotWriteError::Encoding)?;
    collection
        .find_one_and_update(filter, pipeline)
        .return_document(ReturnDocument::After)
        .session(session)
        .await
        .map_err(SlotWriteError::Driver)
}

/// Remove the exact lease only while it is live at the database.
// formal: blocked — Preserve the exact lease filter and holder/fence removal selector. | BSON | agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
pub fn consumption_documents(gate: &str, slot: &Slot) -> bson::error::Result<(Document, Document)> {
    Ok((
        doc! {
            "_id": gate, "format_version": 1_i64,
            "slots": { "$elemMatch": bson::serialize_to_document(slot)? },
            "$expr": { "$gt": [slot.expires_at, "$$NOW"] },
        },
        doc! { "$pull": { "slots": { "holder": &slot.holder, "fence": slot.fence } } },
    ))
}

/// Consume the lease in the same session as publication.
// formal: blocked — Keep the guarded removal within the publication transaction. | MongoDB driver | expired_preparation_and_timestamp_drift_never_authorize_publication
pub async fn write_consumption(
    database: &Database,
    gate: &str,
    slot: &Slot,
    session: &mut ClientSession,
) -> Result<UpdateResult, SlotWriteError> {
    let collection = database.collection::<Document>(AGENT_LOG_GATES);
    let (filter, update) =
        consumption_documents(gate, slot).map_err(|_| SlotWriteError::Encoding)?;
    collection
        .update_one(filter, update)
        .session(session)
        .await
        .map_err(SlotWriteError::Driver)
}

// Every slot constant is literal: request keys are data, never pipeline expressions.
// formal: blocked — Encode the original per-fence minimum with database time. | BSON | agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
fn bounded_slots(input: bson::Bson, slot: &Slot) -> Document {
    doc! {"$map":{
        "input":input,"as":"slot",
        "in":{"$cond":[{"$eq":["$$slot.fence",slot.fence]},
            {"$mergeObjects":["$$slot",{"expires_at":{"$min":[
                slot.expires_at,{"$add":["$$NOW",LEASE_MILLIS]}
            ]}}]},"$$slot"]}
    }}
}
