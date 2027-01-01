//! Complete an older two-step operator admission under its original lease.

use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use layer2_core::sandbox::store::{operator_retirement_operation_id, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxHome};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::{Deserialize, Serialize};

use super::operator_recovery_rules::{
    admission_event_is_proved, operator_admission_is_proved, original_lease_is_restored,
    OperatorAdmission,
};
use super::retirement_finish::DeferredParentWrite;
use super::retirement_seal::{RetireRequest, RetirementReceipt};
use super::{corrupt, ApplyError};
use crate::sandbox_storage::agent_operation::rules::revive_admission_time;
use crate::sandbox_storage::event_records::read_event;
use crate::CoreStore;

const SEAL: &str = "retirement_seal";
const EXPECTED_DEBTS: &str = "retirement_expected_debt_groups";
const NO_EFFECT_PROOFS: &str = "retirement_no_effect_proofs";
const SLOT_RELEASE_ORIGIN: &str = "owner_slot_release_origin";
const OPERATOR_ADMISSION: &str = "operator_retirement_admission";

#[derive(Deserialize)]
struct Admission {
    op_id: String,
    op_fence: u64,
    predecessor: Predecessor,
}

#[derive(Deserialize)]
struct Predecessor {
    status: SandboxStatus,
    revision: u64,
    op_lease: Option<ActiveOpLease>,
}

/// The stored parent as the caller read it in this transaction.
pub struct RetiringParent {
    pub status: SandboxStatus,
    pub revision: i64,
    pub lease: Option<ActiveOpLease>,
    pub row: Document,
    pub aggregate: Sandbox,
}

/// The steps that belong to the admission, the slot release and the Home authority.
pub struct OperatorRecoveryCalls {
    /// The lease that a request gets on this predecessor, or none when it is not admitted.
    pub admitted_lease:
        fn(&RetireRequest<'_>, SandboxStatus, Option<&ActiveOpLease>) -> Option<ActiveOpLease>,
    pub slot_release_origin: fn(&Document, &RetirementReceipt) -> Result<Document, ApplyError>,
    pub unbound_home: fn(&Document, &Sandbox) -> Result<Option<SandboxHome>, SandboxStoreError>,
}

/// The parent write of the completed admission and the row that its inventory is read from.
pub struct RecoveredRetirement {
    pub previous: Document,
    pub retiring_parent: Document,
    pub deferred_parent: DeferredParentWrite,
    pub receipt: RetirementReceipt,
}

/// The predecessor that the stored admission proves.
#[doc(hidden)]
pub struct ProvedAdmission {
    pub predecessor: Sandbox,
    pub previous_lease: Bson,
    pub marker: Document,
    pub receipt: RetirementReceipt,
}

// A conflict can be resolved by returning an existing Retiring parent.
// Unproven admission evidence must never qualify for that success path.
// formal: no decision — Construct the refusal of an admission without proof.
fn unproven() -> ApplyError {
    corrupt("unproven operator retirement admission")
}

// formal: no decision — Encode one value as a document and keep the encoder's error text.
fn encode(value: &impl Serialize) -> Result<Document, ApplyError> {
    mongodb::bson::serialize_to_document(value).map_err(corrupt)
}

/// Rebuild the predecessor and admit the original request on it once more.
// formal: blocked — Read the stored admission and compare it with the parent, its lease and the repeated admission. | BSON and Serde decoders | Decided by sandbox_transactions::operator_recovery_rules::operator_admission_is_proved, sandbox_storage::agent_operation::rules::revive_admission_time and sandbox_transactions::operator_recovery_rules::original_lease_is_restored. | operator_recovery::a_changed_admission_is_never_completed
#[doc(hidden)]
pub fn proved_admission(
    parent: &RetiringParent,
    calls: &OperatorRecoveryCalls,
) -> Result<ProvedAdmission, ApplyError> {
    let lease = parent.lease.as_ref().ok_or_else(unproven)?;
    let marker = parent
        .row
        .get_document(OPERATOR_ADMISSION)
        .map_err(corrupt)?;
    let previous = marker.get_document("predecessor").map_err(corrupt)?;
    let previous_lease = previous.get("op_lease").ok_or_else(unproven)?.clone();
    let admission: Admission =
        mongodb::bson::deserialize_from_document(marker.clone()).map_err(corrupt)?;
    let stored = admission.predecessor;
    let mut predecessor = parent.aggregate.clone();
    predecessor.revision = stored.revision;
    predecessor.status = stored.status;
    predecessor.hydrate_operation_lease(stored.op_lease.clone());
    let facts = OperatorAdmission {
        status: parent.status,
        revision: parent.aggregate.revision,
        predecessor_revision: stored.revision,
        derived_operation: &operator_retirement_operation_id(&predecessor),
        admitted_operation: &admission.op_id,
        admitted_fence: admission.op_fence,
        lease_operation: &lease.op_id,
        lease_fence: lease.op_fence,
        expected_debts: parent.row.contains_key(EXPECTED_DEBTS),
        no_effect_proofs: parent.row.contains_key(NO_EFFECT_PROOFS),
    };
    if !operator_admission_is_proved(&facts) {
        return Err(unproven());
    }
    // The admission writer used MongoDB time for successor(). Recover that
    // instant from the immutable deadline and verify the entire original lease.
    let budget = lease.op_kind.hard_deadline().as_millis();
    let accepted_at_ms =
        revive_admission_time(lease.deadline_at_ms, budget).ok_or_else(unproven)?;
    let request = RetireRequest {
        sandbox_id: &predecessor.id,
        owner: &predecessor.owner,
        op_id: &lease.op_id,
        member: &lease.owner_member,
        now_ms: accepted_at_ms,
    };
    let admitted = (calls.admitted_lease)(&request, stored.status, stored.op_lease.as_ref());
    if !original_lease_is_restored(admitted.as_ref(), lease, |admitted, stored| {
        admitted == stored
    }) {
        return Err(unproven());
    }
    let receipt = RetirementReceipt {
        sandbox_id: predecessor.id.clone(),
        owner: predecessor.owner.clone(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        accepted_at_ms,
    };
    Ok(ProvedAdmission {
        predecessor,
        previous_lease,
        marker: marker.clone(),
        receipt,
    })
}

impl CoreStore {
    /// Prove the stored admission of an operator and prepare the parent write that seals it.
    // formal: blocked — Prove the admission, then its event, and only then prepare the parent write. | MongoDB driver and async function | No choice here. Each step refuses by its own rule before the next one runs. | operator_recovery::an_unproved_admission_reads_no_event
    pub async fn recover_operator_retirement(
        &self,
        session: &mut ClientSession,
        parent: RetiringParent,
        calls: &OperatorRecoveryCalls,
    ) -> Result<RecoveredRetirement, ApplyError> {
        let proved = proved_admission(&parent, calls)?;
        self.require_admission_event(session, &parent, &proved.predecessor)
            .await?;
        recovered_parent(parent, proved, calls)
    }

    /// The old admission wrote its event in the same transaction as the parent.
    // formal: blocked — Read the event of this change of status and refuse a missing or different one. | MongoDB driver and BSON | Decided by sandbox_transactions::operator_recovery_rules::admission_event_is_proved. | operator_recovery::an_unproved_admission_reads_no_event
    async fn require_admission_event(
        &self,
        session: &mut ClientSession,
        parent: &RetiringParent,
        predecessor: &Sandbox,
    ) -> Result<(), ApplyError> {
        let row = self
            .sandbox_events()
            .find_one(admission_event_filter(parent, predecessor)?)
            .session(session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(unproven)?;
        let event = read_event(&row).map_err(ApplyError::Domain)?;
        let change = match event.kind {
            SandboxEventKind::StatusChanged { from, to } => Some((from, to)),
            _ => None,
        };
        if !admission_event_is_proved(
            event.sandbox_id.as_str(),
            change,
            predecessor.id.as_str(),
            predecessor.status,
        ) {
            return Err(unproven());
        }
        Ok(())
    }
}

/// The event of the admission, at a sequence that the parent already counts.
// formal: blocked — Name the Sandbox, the change of status, its time and the last sequence of the parent. | BSON and Serde encoders | No choice here. A row without its last sequence is corrupt. | operator_recovery::the_event_of_an_admission_is_named_exactly
#[doc(hidden)]
pub fn admission_event_filter(
    parent: &RetiringParent,
    predecessor: &Sandbox,
) -> Result<Document, ApplyError> {
    let kind = SandboxEventKind::StatusChanged {
        from: predecessor.status,
        to: SandboxStatus::Retiring,
    };
    Ok(doc! {
        "sandbox_id": predecessor.id.as_str(),
        "record.kind": encode(&kind)?,
        "record.appended_at": &parent.aggregate.updated_at,
        "seq": { "$lte": parent.row.get_i64("last_seq").map_err(corrupt)? },
    })
}

/// Prepare the parent write under the exact stored admission.
// formal: blocked — Release the owner slot, keep an unbound Home and guard the write by the stored admission. | BSON and Serde encoders | No choice here. The owners of the slot and of the Home decide in their own steps, the slot first. | operator_recovery::a_proved_admission_keeps_its_original_lease
#[doc(hidden)]
pub fn recovered_parent(
    parent: RetiringParent,
    proved: ProvedAdmission,
    calls: &OperatorRecoveryCalls,
) -> Result<RecoveredRetirement, ApplyError> {
    let ProvedAdmission {
        predecessor,
        previous_lease,
        marker,
        receipt,
    } = proved;
    let release = (calls.slot_release_origin)(&parent.row, &receipt)?;
    let mut retiring_sandbox = parent.aggregate;
    retiring_sandbox.lifecycle.owner_slot_released = true;
    let mut set_fields = doc! {
        "owner_slot_released": true,
        SLOT_RELEASE_ORIGIN: release,
        "work_pending": false,
        "work_lease_expires_at": Bson::Null,
    };
    if let Some(home) =
        (calls.unbound_home)(&parent.row, &predecessor).map_err(ApplyError::Domain)?
    {
        set_fields.insert("record.lifecycle.home", encode(&home)?);
        retiring_sandbox.lifecycle.home = Some(Box::new(home));
    }
    let mut retiring_parent = parent.row.clone();
    retiring_parent.insert("owner_slot_released", true);
    let deferred_parent = DeferredParentWrite {
        owner: predecessor.owner.clone(),
        previous_status: SandboxStatus::Retiring,
        current_fence: Some(receipt.op_fence),
        previous_seq: parent.row.get_i64("last_seq").map_err(corrupt)?,
        admission_guard: doc! {
            "owner": predecessor.owner.as_str(),
            "revision": parent.revision,
            "op_lease": parent.row.get_document("op_lease").map_err(corrupt)?,
            OPERATOR_ADMISSION: marker,
            SEAL: { "$exists": false },
        },
        set_fields,
        unset_fields: doc! {},
        retiring_sandbox,
    };
    Ok(RecoveredRetirement {
        previous: inventory_row(parent.row, previous_lease, predecessor.status)?,
        retiring_parent,
        deferred_parent,
        receipt,
    })
}

/// Use only predecessor fields durably retained by the operator transaction.
/// In particular the original Create lease qualifies its mint guard and the
/// failed predecessor status qualifies inherited Home-release evidence.
// formal: blocked — Put the stored lease and status of the predecessor back into the parent row. | BSON | No choice here. A row without its record is corrupt. | operator_recovery::a_proved_admission_keeps_its_original_lease
fn inventory_row(
    mut row: Document,
    previous_lease: Bson,
    status: SandboxStatus,
) -> Result<Document, ApplyError> {
    row.insert("op_lease", previous_lease);
    row.insert("status", status.as_str());
    row.get_document_mut("record")
        .map_err(corrupt)?
        .insert("status", status.as_str());
    Ok(row)
}
