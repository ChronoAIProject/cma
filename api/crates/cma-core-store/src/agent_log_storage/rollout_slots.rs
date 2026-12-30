//! MongoDB writes for the durable Agent log preparation slots.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{self, doc, Binary, DateTime, Document},
    options::ReturnDocument,
    results::UpdateResult,
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};

use super::{
    publication_admission::{
        publication_identity, Admission, AdmissionKind, GateName, PublicationIdentity,
    },
    rollout_policy::{invalid, GateRecord},
    AGENT_LOG_GATES,
};
use crate::agent_log_reader_rules::{
    gate_successor_revision, gate_write_matched, preparation_expiry, preparation_permit_matches,
    preparation_slot_gate, preparation_slot_matches, rollout_slot_capacity,
    select_preparation_slot, PreparationGrant, PreparationSlotClaim, PreparationSlotGate,
    PreparationSlotObservation, LEASE_MILLIS,
};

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

#[derive(Debug, Clone)]
pub struct PreparationPermit {
    name: GateName,
    slot: Slot,
}

#[derive(Debug)]
pub enum PreparationPermitError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for PreparationPermitError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

/// The admission kind determines whether a bootstrap preparation slot exists.
// formal: blocked — Translate the retained BSON kind into the verified gate and back. | BSON admission kind | agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
pub fn preparation_gate(kind: AdmissionKind) -> Option<GateName> {
    let grant = match kind {
        AdmissionKind::Activation => PreparationGrant::Activation,
        AdmissionKind::Rollover => PreparationGrant::Rollover,
        AdmissionKind::CapacityRecovery => PreparationGrant::Recovery,
    };
    match preparation_slot_gate(grant) {
        PreparationSlotGate::Segments => Some(GateName::Segments),
        PreparationSlotGate::Recovery => Some(GateName::CapacityRecovery),
        PreparationSlotGate::None => None,
    }
}

/// Apply a preparation claim against the validated gate from the caller's session.
// formal: blocked — Preserve slot order, BSON expiry and the original guarded write. | MongoDB driver and BSON | preparation_slots_bound_cross_replica_work_and_fence_reclaimed_holders
pub async fn claim_preparation_slot(
    database: &Database,
    mut gate: GateRecord,
    admission: &Admission,
    operation: &PublicationIdentity,
    now: DateTime,
    session: &mut ClientSession,
) -> Result<PreparationPermit, PreparationPermitError> {
    let name = gate.name;
    let holder = publication_identity(&admission.agent_id, &admission.incarnation, &operation.key);
    let observations: Vec<_> = gate
        .slots
        .iter()
        .map(|slot| PreparationSlotObservation {
            holder_matches: slot.holder == holder,
            fingerprint_matches: slot.fingerprint == operation.fingerprint,
            expires_at: slot.expires_at.timestamp_millis(),
        })
        .collect();
    let (replace, replaced_expiry) = match select_preparation_slot(
        &observations,
        now.timestamp_millis(),
        rollout_slot_capacity(name == GateName::CapacityRecovery),
    ) {
        PreparationSlotClaim::Reclaim(index) => (Some(index), None),
        PreparationSlotClaim::ReplaceExpired(index) => {
            (Some(index), Some(gate.slots[index].expires_at))
        }
        PreparationSlotClaim::Append => (None, None),
        PreparationSlotClaim::FingerprintConflict(_) => {
            return Err(SandboxStoreError::Conflict.into());
        }
        PreparationSlotClaim::Busy => {
            return Err(SandboxStoreError::Unavailable(
                "Agent log preparation slots are busy".into(),
            )
            .into());
        }
    };
    let fence = gate_successor_revision(gate.admission_fence).ok_or_else(invalid)?;
    let expires_at = preparation_expiry(now.timestamp_millis()).ok_or_else(invalid)?;
    let slot = Slot {
        holder,
        fingerprint: operation.fingerprint.clone(),
        fence,
        expires_at: DateTime::from_millis(expires_at),
    };
    if let Some(index) = replace {
        gate.slots[index] = slot.clone();
    } else {
        gate.slots.push(slot.clone());
    }
    let result = write_claim(
        database,
        SlotClaim {
            gate: name.as_str(),
            revision: gate.revision,
            admission_fence: gate.admission_fence,
            replaced_expiry,
            slots: &gate.slots,
            slot: &slot,
        },
        session,
    )
    .await
    .map_err(slot_write_error)?;
    returned_permit(name, &slot, result)
}

impl PreparationPermit {
    // formal: blocked — Observe the stored admission/slot BSON values for the verified binding. | BSON | agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
    pub fn validate_admission(&self, admission: &Admission) -> Result<(), SandboxStoreError> {
        let expected_name = preparation_gate(admission.kind).ok_or_else(invalid)?;
        if !preparation_permit_matches(
            self.name == expected_name,
            (&self.slot.holder, &admission.id),
            self.slot.fingerprint == admission.fingerprint,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    /// Fence token for the staged generation; never use the gate policy revision
    /// as a preparation lease, since independent claims share that revision.
    pub fn fence(&self) -> i64 {
        self.slot.fence
    }

    /// Renew ongoing bounded preparation without changing its generation fence.
    /// The exact current lease must still be live according to database time.
    // formal: blocked — Keep the existing MongoDB time cap, fence and post-write bound proof. | MongoDB driver | ahead_client_clock_cannot_extend_preparation_authority
    pub async fn renew(
        &self,
        database: &Database,
        now: DateTime,
        session: &mut ClientSession,
    ) -> Result<Self, PreparationPermitError> {
        let mut renewed = self.clone();
        renewed.slot.expires_at =
            DateTime::from_millis(preparation_expiry(now.timestamp_millis()).ok_or_else(invalid)?);
        let result = write_renewal(
            database,
            self.name.as_str(),
            &self.slot,
            &renewed.slot,
            session,
        )
        .await
        .map_err(slot_write_error)?;
        returned_permit(self.name, &renewed.slot, result)
    }

    /// Consume in the publication transaction, after domain/source revalidation.
    /// Gate closure preserves exact accepted work; expiry/replacement rejects it.
    /// A failed transaction restores the slot together with every other write.
    // formal: blocked — Remove the exact admitted lease in the caller session. | MongoDB driver | expired_preparation_and_timestamp_drift_never_authorize_publication
    pub async fn consume(
        &self,
        database: &Database,
        admission: &Admission,
        session: &mut ClientSession,
    ) -> Result<(), PreparationPermitError> {
        self.validate_admission(admission)?;
        let result = write_consumption(database, self.name.as_str(), &self.slot, session)
            .await
            .map_err(slot_write_error)?;
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }
}

// formal: blocked — Decode the returned gate and find its unique verified slot. | BSON | preparation_slots_bound_cross_replica_work_and_fence_reclaimed_holders
fn returned_permit(
    name: GateName,
    requested: &Slot,
    row: Option<Document>,
) -> Result<PreparationPermit, PreparationPermitError> {
    let gate = GateRecord::read(name, row.ok_or(SandboxStoreError::Conflict)?)?;
    let slot = gate
        .slots
        .into_iter()
        .find(|slot| {
            preparation_slot_matches(
                (&slot.holder, slot.fence, slot.expires_at.timestamp_millis()),
                (
                    &requested.holder,
                    requested.fence,
                    requested.expires_at.timestamp_millis(),
                ),
                slot.fingerprint == requested.fingerprint,
            )
        })
        .ok_or_else(invalid)?;
    Ok(PreparationPermit { name, slot })
}

fn slot_write_error(error: SlotWriteError) -> PreparationPermitError {
    match error {
        SlotWriteError::Encoding => invalid().into(),
        SlotWriteError::Driver(error) => PreparationPermitError::Driver(error),
    }
}
