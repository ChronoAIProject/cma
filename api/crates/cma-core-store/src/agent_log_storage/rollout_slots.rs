//! MongoDB writes for the durable Agent log preparation slots.

use mongodb::{
    bson::{self, doc, Binary, DateTime, Document},
    options::ReturnDocument,
    results::UpdateResult,
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};

use super::{encode_gate_fence, AGENT_LOG_GATES};

#[doc(hidden)]
pub mod rules;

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
    // formal: core — Preserve the gate CAS, expiry guard and literal slot constants. | BSON | Encode the supplied plan. | rules::claim
    pub fn documents(&self) -> bson::error::Result<(Document, Vec<Document>)> {
        let plan = rules::claim(
            self.gate,
            self.revision,
            self.admission_fence,
            self.slot.expires_at,
            self.replaced_expiry,
            self.slots,
            self.slot.fence,
        );
        let (future, proposed) = plan.future;
        let mut conditions = vec![doc! { future: [proposed, plan.now] }];
        if let Some((expired, previous)) = plan.expired {
            conditions.push(doc! { expired: [previous, plan.now] });
        }
        let mut filter = encode_gate_fence(&plan.gate);
        filter.insert(plan.expression, doc! { (plan.conjunction): conditions });
        let source = doc! { (plan.literal): bson::serialize_to_bson(plan.slots)? };
        let slots = bounded_slots(source.into(), self.slot);
        Ok((
            filter,
            vec![doc! { (plan.set): {
                (plan.slots_field): slots, (plan.gate.admission.0): plan.new_fence,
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
// formal: core — Preserve the three server-time and renewal guards. | BSON | Encode the supplied plan. | rules::renewal
pub fn renewal_documents(
    gate: &str,
    current: &Slot,
    renewed: &Slot,
) -> bson::error::Result<(Document, Vec<Document>)> {
    let plan = rules::renewal(gate, current, current.expires_at, renewed.expires_at);
    let (id, gate) = plan.identity;
    let (version, format) = plan.format;
    let (live, expires) = plan.live;
    let (monotone, proposed) = plan.later;
    let cap = encode_lease_cap(&plan.cap);
    Ok((
        doc! {
            id: gate, version: format,
            (plan.slots): { (plan.membership): bson::serialize_to_document(plan.incumbent)? },
            (plan.expression): { (plan.conjunction): [
                { live: [expires, plan.cap.now] },
                { monotone: [proposed, expires] },
                { (plan.within): [expires, cap] },
            ] },
        },
        vec![
            doc! { (plan.set): { (plan.slots): bounded_slots(plan.existing_slots.into(), renewed) } },
        ],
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
// formal: core — Preserve the exact lease filter and holder/fence removal selector. | BSON | Encode the supplied plan. | rules::consumption
pub fn consumption_documents(gate: &str, slot: &Slot) -> bson::error::Result<(Document, Document)> {
    let plan = rules::consumption(gate, slot, slot.expires_at, &slot.holder, slot.fence);
    let (id, identity) = plan.identity;
    let (version, format) = plan.format;
    let (live, expiry) = plan.live;
    let (holder, member) = plan.holder;
    let (fence, generation) = plan.fence;
    Ok((
        doc! {
            id: identity, version: format,
            (plan.slots): { (plan.membership): bson::serialize_to_document(plan.incumbent)? },
            (plan.expression): { live: [expiry, plan.now] },
        },
        doc! { (plan.pull): { (plan.slots): { holder: member, fence: generation } } },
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
// formal: core — Encode the original per-fence minimum with database time. | BSON | Encode the supplied plan. | rules::bounded
fn bounded_slots(input: bson::Bson, slot: &Slot) -> Document {
    let plan = rules::bounded(input, slot.fence, slot.expires_at);
    let cap = encode_lease_cap(&plan.cap);
    doc! { (plan.map): {
        (plan.input_field): plan.input, (plan.as_field): plan.alias,
        (plan.in_field): { (plan.condition): [
            { (plan.equality): [plan.source_fence, plan.fence] },
            { (plan.merge): [plan.source_slot, { (plan.expiry_field): { (plan.minimum): [plan.proposed, cap] } }] },
            plan.source_slot,
        ] },
    } }
}

fn encode_lease_cap(cap: &rules::LeaseCap) -> Document {
    doc! { (cap.add): [cap.now, cap.millis] }
}
