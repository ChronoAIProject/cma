//! Bounded cross-replica bootstrap leases. Immutable admission survives closure;
//! a lease is separate, expiring authority to perform and publish preparation.
use super::*;
use crate::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_admission::{Admission, AdmissionKind},
};
use crate::{
    agent_log_reader_rules::{
        gate_successor_revision, gate_write_matched, preparation_expiry, preparation_slot_matches,
        select_preparation_slot, PreparationSlotClaim, PreparationSlotObservation,
    },
    agent_log_storage::rollout_slots::{
        write_claim, write_consumption, write_renewal, SlotClaim, SlotWriteError,
    },
};
use mongodb::bson::DateTime;

pub use crate::agent_log_storage::rollout_slots::Slot;

#[derive(Debug, Clone)]
pub struct Permit {
    name: GateName,
    slot: Slot,
}

// formal: open — Set the exact slot cap for each rollout gate.
fn limit(name: GateName) -> usize {
    match name {
        GateName::Segments => 2,
        GateName::CapacityRecovery => 1,
    }
}

// formal: open — Validate stored slot count, holder, fingerprint, fence, expiry and uniqueness.
pub(super) fn validate(gate: &GateRecord) -> Result<(), SandboxStoreError> {
    let mut holders = HashSet::new();
    let mut fences = HashSet::new();
    if gate.slots.len() > limit(gate.name)
        || gate.slots.iter().any(|slot| {
            slot.holder.is_empty()
                || slot.holder.len() > 1200
                || !super::super::digest::valid_digest(&slot.fingerprint)
                || slot.fence < 1
                || slot.fence > gate.admission_fence
                || slot.expires_at.timestamp_millis() <= 0
                || !holders.insert(&slot.holder)
                || !fences.insert(slot.fence)
        })
    {
        return Err(invalid());
    }
    Ok(())
}

/// Claim/reclaim one slot after exact admission has been committed or observed.
/// Reclaim always issues a new fence, including for the same logical request.
/// Server time caps expiry, so a client-ahead clock cannot extend the lease.
/// Commit uncertainty must be reconciled before this permit is used.
// formal: open — Select and write the exact preparation slot and successor fence.
pub async fn claim(
    database: &Database,
    agent: &Agent,
    operation: &PublicationIdentity,
    admission: &Admission,
    now: DateTime,
    session: &mut ClientSession,
) -> Result<Option<Permit>, TransactionLogError> {
    admission.permits(agent, operation, admission.kind)?;
    let name = match admission.kind {
        AdmissionKind::Activation => GateName::Segments,
        AdmissionKind::CapacityRecovery => GateName::CapacityRecovery,
        AdmissionKind::Rollover => return Ok(None),
    };
    let mut gate = read(database, name, session).await?.ok_or_else(invalid)?;
    let holder = publication::identity(&admission.agent_id, &admission.incarnation, &operation.key);
    let observations: Vec<_> = gate
        .slots
        .iter()
        .map(|slot| PreparationSlotObservation {
            holder_matches: slot.holder == holder,
            fingerprint_matches: slot.fingerprint == operation.fingerprint,
            expires_at: slot.expires_at.timestamp_millis(),
        })
        .collect();
    let (replace, replaced_expiry) =
        match select_preparation_slot(&observations, now.timestamp_millis(), limit(name)) {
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
    Ok(Some(returned_permit(name, &slot, result)?))
}

impl Permit {
    // formal: open — Bind the permit to the exact admission gate, holder and fingerprint.
    pub fn validate_admission(&self, admission: &Admission) -> Result<(), SandboxStoreError> {
        let expected_name = match admission.kind {
            AdmissionKind::Activation => GateName::Segments,
            AdmissionKind::CapacityRecovery => GateName::CapacityRecovery,
            AdmissionKind::Rollover => return Err(invalid()),
        };
        if self.name != expected_name
            || self.slot.holder != admission.id
            || self.slot.fingerprint != admission.fingerprint
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    /// Fence token for the staged generation; never use the gate policy revision
    /// as a preparation lease, since independent claims share that revision.
    // formal: no decision — Project the stored generation fence.
    pub fn fence(&self) -> i64 {
        self.slot.fence
    }

    /// Renew ongoing bounded preparation without changing its generation fence.
    /// The exact current lease must still be live according to database time.
    // formal: open — Retain the exact fence while advancing the permitted lease deadline.
    pub async fn renew(
        &self,
        database: &Database,
        now: DateTime,
        session: &mut ClientSession,
    ) -> Result<Self, TransactionLogError> {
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
    // formal: open — Consume only the exact admitted lease in the publication transaction.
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
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }
}

// formal: open — Require the exact requested lease in the driver postimage.
fn returned_permit(
    name: GateName,
    requested: &Slot,
    row: Option<Document>,
) -> Result<Permit, TransactionLogError> {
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
    Ok(Permit { name, slot })
}

// formal: open — Translate slot encoding and driver errors into their original variants.
fn slot_write_error(error: SlotWriteError) -> TransactionLogError {
    match error {
        SlotWriteError::Encoding => invalid().into(),
        SlotWriteError::Driver(error) => TransactionLogError::Driver(error),
    }
}
