//! Bounded cross-replica bootstrap leases. Immutable admission survives closure;
//! a lease is separate, expiring authority to perform and publish preparation.
use super::*;
use crate::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_admission::Admission,
};
use crate::agent_log_storage::{
    publication_admission::{fingerprint, rules::DigestKind},
    rollout_slots::{
        rules::{self, ClaimRefusal, ClaimRow, PermitBinding, SlotFacts},
        write_claim, write_consumption, write_renewal, SlotClaim, SlotWriteError,
    },
};
use mongodb::bson::{spec::BinarySubtype, Binary, DateTime};

pub use crate::agent_log_storage::rollout_slots::Slot;

#[derive(Debug, Clone)]
pub struct Permit {
    name: GateName,
    slot: Slot,
}

// formal: core — Validate exact stored slot facts and distinct custody. | BSON | Observe the stored slot fields. | agent_log_storage::rollout_slots::rules::stored_preparation_slots_valid
pub(super) fn validate(gate: &GateRecord) -> Result<(), SandboxStoreError> {
    let slots: Vec<_> = gate.slots.iter().map(slot_facts).collect();
    if !rules::stored_preparation_slots_valid(gate.name, gate.admission_fence, &slots) {
        return Err(invalid());
    }
    Ok(())
}

// formal: blocked — Project each exact stored slot field through its BSON representation. | BSON binary subtype | No choice here. agent_log_storage::publication_admission::fingerprint names the subtype. | agent_log_encoding::every_subtype_code_keeps_its_kind_and_payload
fn slot_facts(slot: &Slot) -> SlotFacts<'_> {
    SlotFacts {
        holder: &slot.holder,
        fingerprint: fingerprint(&slot.fingerprint),
        fence: slot.fence,
        expires_at: slot.expires_at.timestamp_millis(),
    }
}

/// Claim/reclaim one slot after exact admission has been committed or observed.
/// Reclaim always issues a new fence, including for the same logical request.
/// Server time caps expiry, so a client-ahead clock cannot extend the lease.
/// Commit uncertainty must be reconciled before this permit is used.
// formal: core — Claim a slot only at the gate of this admission kind. | MongoDB and BSON | Read the gate on the caller's session, then write the slot that claimed_slot selects. | agent_log_storage::rollout_slots::rules::preparation_gate
pub async fn claim(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    admission: &Admission,
    now: DateTime,
    session: &mut ClientSession,
) -> Result<Option<Permit>, TransactionLogError> {
    admission.permits(agent, operation, admission.kind)?;
    let Some(name) = rules::preparation_gate(admission.kind) else {
        return Ok(None);
    };
    let gate = read(database, name, session).await?.ok_or_else(invalid)?;
    let holder = publication::identity(&admission.agent_id, &admission.incarnation, &operation.key);
    let claimed = claimed_slot(name, &gate, &holder, &operation.fingerprint, now)?;
    let result = write_claim(
        database,
        SlotClaim {
            gate: name.as_str(),
            revision: gate.revision,
            admission_fence: gate.admission_fence,
            replaced_expiry: claimed.replaced_expiry,
            slots: &claimed.slots,
            slot: &claimed.slot,
        },
        session,
    )
    .await
    .map_err(slot_write_error)?;
    Ok(Some(returned_permit(name, &claimed.slot, result)?))
}

struct ClaimedSlot {
    slot: Slot,
    slots: Vec<Slot>,
    replaced_expiry: Option<DateTime>,
}

// formal: core — Select the exact preparation slot and its successor fence. | BSON | Project the stored slots, encode the selection and report busy slots as unavailable. | agent_log_storage::rollout_slots::rules::prepare_claim
fn claimed_slot(
    name: GateName,
    gate: &GateRecord,
    holder: &str,
    requested: &Binary,
    now: DateTime,
) -> Result<ClaimedSlot, SandboxStoreError> {
    let requested_fingerprint = fingerprint(requested);
    let slots: Vec<_> = gate.slots.iter().map(slot_facts).collect();
    let selection = rules::prepare_claim(
        name,
        &slots,
        holder,
        &requested_fingerprint,
        gate.admission_fence,
        now.timestamp_millis(),
    )
    .map_err(|error| match error {
        ClaimRefusal::Conflict => SandboxStoreError::Conflict,
        ClaimRefusal::Busy => {
            SandboxStoreError::Unavailable("Agent log preparation slots are busy".into())
        }
        ClaimRefusal::Invalid => invalid(),
    })?;
    let fingerprint = selection.slot.fingerprint;
    let subtype = match fingerprint.kind {
        DigestKind::Generic => BinarySubtype::Generic,
        DigestKind::Reserved(code) => BinarySubtype::Reserved(code),
        DigestKind::UserDefined(code) => BinarySubtype::UserDefined(code),
        DigestKind::Driver(code) => BinarySubtype::from(code),
    };
    let slot = Slot {
        holder: selection.slot.holder,
        fingerprint: Binary {
            subtype,
            bytes: fingerprint.bytes.to_vec(),
        },
        fence: selection.slot.fence,
        expires_at: DateTime::from_millis(selection.slot.expires_at),
    };
    let slots: Vec<_> = selection
        .rows
        .into_iter()
        .map(|row| match row {
            ClaimRow::Existing(index) => gate.slots[index].clone(),
            ClaimRow::Issued => slot.clone(),
        })
        .collect();
    Ok(ClaimedSlot {
        slot,
        slots,
        replaced_expiry: selection.replaced_expiry.map(DateTime::from_millis),
    })
}

impl Permit {
    // formal: core — Bind the permit to the exact gate, receipt and fingerprint. | BSON | Observe the actual receipt and slot fields. | agent_log_storage::rollout_slots::rules::bind_preparation_permit
    pub fn validate_admission(&self, admission: &Admission) -> Result<(), SandboxStoreError> {
        match rules::bind_preparation_permit(
            self.name,
            &slot_facts(&self.slot),
            admission.kind,
            &admission.id,
            &fingerprint(&admission.fingerprint),
        ) {
            PermitBinding::Bound => Ok(()),
            PermitBinding::Invalid => Err(invalid()),
            PermitBinding::Conflict => Err(SandboxStoreError::Conflict),
        }
    }

    /// Fence token for the staged generation; never use the gate policy revision
    /// as a preparation lease, since independent claims share that revision.
    // formal: no decision — Project the stored generation fence.
    pub fn fence(&self) -> i64 {
        self.slot.fence
    }

    /// Renew ongoing bounded preparation without changing its generation fence.
    /// The exact current lease must still be live according to database time.
    // formal: core — Retain the exact authority while advancing the requested deadline. | BSON and MongoDB | Keep the driver lease renewal and require its exact postimage through returned_slot_index. | agent_log_storage::rollout_slots::rules::renewed_preparation_slot
    pub async fn renew(
        &self,
        database: &Database,
        now: DateTime,
        session: &mut ClientSession,
    ) -> Result<Self, TransactionLogError> {
        let planned = rules::renewed_preparation_slot(
            rules::Slot {
                holder: self.slot.holder.clone(),
                fingerprint: &self.slot.fingerprint,
                fence: self.slot.fence,
                expires_at: self.slot.expires_at.timestamp_millis(),
            },
            now.timestamp_millis(),
        )
        .ok_or_else(invalid)?;
        let renewed = Slot {
            holder: planned.holder,
            fingerprint: (*planned.fingerprint).clone(),
            fence: planned.fence,
            expires_at: DateTime::from_millis(planned.expires_at),
        };
        let result = write_renewal(database, self.name.as_str(), &self.slot, &renewed, session)
            .await
            .map_err(slot_write_error)?;
        returned_permit(self.name, &renewed, result)
    }

    /// Consume in the publication transaction, after domain/source revalidation.
    /// Gate closure preserves exact accepted work; expiry/replacement rejects it.
    /// A failed transaction restores the slot together with every other write.
    // formal: core — Consume only the exact admitted lease in the publication transaction. | MongoDB | Bind the permit to the admission with its own rule, execute the live-slot update and accept only one matched row. | agent_log_reader_rules::gate_write_matched
    pub async fn consume(
        &self,
        database: &Database,
        admission: &Admission,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        self.validate_admission(admission)?;
        let result = write_consumption(database, self.name.as_str(), &self.slot, session)
            .await
            .map_err(slot_write_error)?;
        Ok(confirm_write(result.matched_count)?)
    }
}

// formal: core — Require the exact requested lease in the decoded driver postimage. | BSON | Decode and project the actual returned slots. | agent_log_storage::rollout_slots::rules::returned_slot_index
fn returned_permit(
    name: GateName,
    requested: &Slot,
    row: Option<Document>,
) -> Result<Permit, TransactionLogError> {
    let gate = GateRecord::read(name, row.ok_or(SandboxStoreError::Conflict)?)?;
    let slots: Vec<_> = gate.slots.iter().map(slot_facts).collect();
    let index = rules::returned_slot_index(&slots, &slot_facts(requested)).ok_or_else(invalid)?;
    let slot = gate.slots.into_iter().nth(index).ok_or_else(invalid)?;
    Ok(Permit { name, slot })
}

// formal: core — Map BSON encoding failure to the gate error and forward the opaque driver error. | BSON and MongoDB driver | Render the selected error. | agent_log_storage::rollout_slots::rules::slot_write_driver
fn slot_write_error(error: SlotWriteError) -> TransactionLogError {
    match rules::slot_write_driver(error) {
        None => invalid().into(),
        Some(error) => TransactionLogError::Driver(error),
    }
}
