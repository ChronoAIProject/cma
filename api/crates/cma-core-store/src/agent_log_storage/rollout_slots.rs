//! MongoDB writes for the durable Agent log preparation slots.

use super::{encode_gate_fence, AGENT_LOG_GATES};
use mongodb::{
    bson::{self, doc, DateTime, Document},
    options::ReturnDocument,
    results::UpdateResult,
    ClientSession, Database,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[doc(hidden)]
pub mod rules;

pub type Slot = rules::Slot<mongodb::bson::Binary, DateTime>;

/// The stored fields of a preparation slot, in their original order.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSlot<Holder, Fingerprint, Expiry> {
    holder: Holder,
    fingerprint: Fingerprint,
    fence: i64,
    expires_at: Expiry,
}

impl<Fingerprint: Serialize, Expiry: Serialize> Serialize for rules::Slot<Fingerprint, Expiry> {
    // formal: blocked — Write the four fields of the slot. | Serde | The format writes the fields in their stored order. | agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
    fn serialize<S: Serializer>(&self, target: S) -> Result<S::Ok, S::Error> {
        StoredSlot {
            holder: &self.holder,
            fingerprint: &self.fingerprint,
            fence: self.fence,
            expires_at: &self.expires_at,
        }
        .serialize(target)
    }
}

impl<'de, Fingerprint: Deserialize<'de>, Expiry: Deserialize<'de>> Deserialize<'de>
    for rules::Slot<Fingerprint, Expiry>
{
    // formal: blocked — Read the four fields of the slot. | Serde | The format reads the fields and refuses an unknown one. | agent_log_encoding::a_stored_slot_and_gate_proof_keep_their_exact_shape
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        StoredSlot::deserialize(source).map(|slot| Self {
            holder: slot.holder,
            fingerprint: slot.fingerprint,
            fence: slot.fence,
            expires_at: slot.expires_at,
        })
    }
}

pub struct SlotClaim<'a> {
    pub gate: &'a str,
    pub revision: i64,
    pub admission_fence: i64,
    pub replaced_expiry: Option<DateTime>,
    pub slots: &'a [Slot],
    pub slot: &'a Slot,
}

pub type SlotWriteError = rules::SlotWriteFailure<mongodb::error::Error>;

impl SlotClaim<'_> {
    /// Match the observed gate and cap the new or replaced slot with database time.
    // formal: core — Preserve the gate CAS, expiry guard and literal slot constants. | BSON | Encode the supplied plan. | agent_log_storage::rollout_slots::rules::claim
    pub fn documents(&self) -> bson::error::Result<(Document, Vec<Document>)> {
        let plan = rules::claim(
            self.gate,
            self.revision,
            self.admission_fence,
            self.slot,
            self.replaced_expiry,
            self.slots,
        );
        let (future, proposed) = plan.future;
        let mut conditions = vec![doc! { future: [proposed, plan.now] }];
        if let Some((expired, previous)) = plan.expired {
            conditions.push(doc! { expired: [previous, plan.now] });
        }
        let mut filter = encode_gate_fence(&plan.gate);
        filter.insert(plan.expression, doc! { (plan.conjunction): conditions });
        let source = doc! { (plan.literal): bson::serialize_to_bson(plan.slots)? };
        let slots = bounded_slots(source.into(), plan.slot);
        Ok((
            filter,
            vec![doc! { (plan.set): {
                (plan.slots_field): slots, (plan.gate.admission.0): plan.new_fence,
            }}],
        ))
    }
}

/// Claim or replace a slot in the caller's session and return the new gate row.
// formal: core — Claim or replace a slot only under the observed gate and an ended lease. | MongoDB driver | The planned filter and update run in the caller's session and the changed row comes back. | agent_log_storage::rollout_slots::rules::claim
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
// formal: core — Preserve the three server-time and renewal guards. | BSON | Encode the supplied plan. | agent_log_storage::rollout_slots::rules::renewal
pub fn renewal_documents(
    gate: &str,
    current: &Slot,
    renewed: &Slot,
) -> bson::error::Result<(Document, Vec<Document>)> {
    let plan = rules::renewal(gate, current, renewed);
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
            doc! { (plan.set): { (plan.slots): bounded_slots(plan.existing_slots.into(), plan.renewed) } },
        ],
    ))
}

/// Renew the live lease in the caller's session and return the new gate row.
// formal: core — Renew only the exact live lease, within the cap of the database time. | MongoDB driver | The planned filter and update run in the caller's session and the changed row comes back. | agent_log_storage::rollout_slots::rules::renewal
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
// formal: core — Preserve the exact lease filter and holder/fence removal selector. | BSON | Encode the supplied plan. | agent_log_storage::rollout_slots::rules::consumption
pub fn consumption_documents(gate: &str, slot: &Slot) -> bson::error::Result<(Document, Document)> {
    let plan = rules::consumption(gate, slot);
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
// formal: core — Remove only the exact lease that is live at the database. | MongoDB driver | The planned filter and update run in the publication's session. | agent_log_storage::rollout_slots::rules::consumption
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
// formal: core — Encode the original per-fence minimum with database time. | BSON | Encode the supplied plan. | agent_log_storage::rollout_slots::rules::bounded
fn bounded_slots(input: bson::Bson, slot: &Slot) -> Document {
    let plan = rules::bounded(input, slot);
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

// formal: blocked — Write the time and the milliseconds of the cap as one sum. | BSON | The rule fixed every value before. | agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
fn encode_lease_cap(cap: &rules::LeaseCap) -> Document {
    doc! { (cap.add): [cap.now, cap.millis] }
}
