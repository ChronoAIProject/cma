//! The guarded write of a Sandbox row whose runtime was lost.

use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{SandboxRuntimeLossRequest, SandboxStoreError},
    Sandbox,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};
use serde::Serialize;

use super::agent_records::rules::{stored_shard_matches, StoredShard};
use super::retirement_child_fence::rules::ACTION_FIELD;
use super::sandbox_records::{sandbox_replacement_fields, SandboxRowSchema};
use super::{record_bson, signed};
use crate::guarded::{check_fence, lifecycle_admission_filter, FenceCheck, GuardedWriteError};
use crate::sandbox_transactions::ApplyError;
use crate::work_lease_update::{replacement, OWN_RUNTIME_VERSIONS};
use crate::work_schema::envelope::query;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{
    direct_revive, lease_column, loss_marks, loss_replacement, loss_revive, revive_confirmed,
    revive_in_flight, AdmittedField, LeaseColumn, LossMarks, LossReplacement, LossRevive,
    ReviveFacts, ReviveRow,
};

/// The names that the application fixes for this row.
#[derive(Clone, Copy)]
pub struct LossSchema {
    pub row: SandboxRowSchema,
    /// The image of the revive that this loss admits.
    pub image: &'static str,
    /// The receiver observation beside a retirement action.
    pub observation: &'static str,
    /// The fields that a new lifecycle operation starts without.
    pub reset: &'static [&'static str],
}

/// The row as it was read, and the Sandbox that replaces it.
pub struct LossWrite<'a> {
    pub current: &'a Sandbox,
    pub row: &'a Document,
    pub next: &'a Sandbox,
    pub request: &'a SandboxRuntimeLossRequest,
    pub expected_revision: u64,
    pub last_seq: u64,
    pub image: Option<&'a str>,
    /// The encoded retirement action that this loss completes.
    pub retirement: Option<Bson>,
}

pub enum LossWritten {
    /// The write also stored these fields of a revive.
    Stored(Option<Document>),
    /// Another operation has taken the fence.
    Stale,
    /// The fence is unchanged, but the row has moved on.
    Superseded,
}

struct LossChange {
    marks: LossMarks,
    admission: Option<Document>,
    stages: Vec<Document>,
}

// formal: no decision — Name a refusal of the row as it was read.
fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}

// formal: blocked — Keep the kind of a refused or failed guarded write. | MongoDB driver error | One target for each error. | runtime_loss::a_guard_that_cannot_be_encoded_is_corrupt
pub(super) fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Invalid(message) => corrupt(message),
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
    }
}

// formal: blocked — Encode one value of the row. | BSON | A value that cannot be encoded is corrupt. | runtime_loss::a_direct_revive_is_stored_with_its_routing_fields
fn encoded(value: &impl Serialize) -> Result<Bson, ApplyError> {
    record_bson(value).map_err(corrupt)
}

impl CoreStore {
    /// `owner_epoch` and `retained_revive` read what other owners store in the same row.
    // formal: blocked — Replace the row and name the end of the write. | MongoDB driver | One word for each end. The guard, the marks and the end have their own rules. | runtime_loss::a_direct_revive_is_stored_with_its_routing_fields
    pub async fn replace_lost_runtime(
        &self,
        session: &mut ClientSession,
        schema: LossSchema,
        write: LossWrite<'_>,
        owner_epoch: impl Fn(&Document) -> Result<u64, ApplyError>,
        retained_revive: impl Fn(
            &Document,
            &Sandbox,
            &Sandbox,
            &ActiveOpLease,
            u64,
        ) -> Result<Document, ApplyError>,
    ) -> Result<LossWritten, ApplyError> {
        let change = loss_change(schema, &write, owner_epoch, retained_revive)?;
        let predicate = loss_predicate(&write, change.marks)?;
        let end = self
            .guarded_recovery_replacement(session, write.current, predicate, change.stages)
            .await
            .map_err(guard_error)?;
        Ok(match end {
            FenceCheck::Current => LossWritten::Stored(change.admission),
            FenceCheck::StaleFence => LossWritten::Stale,
            FenceCheck::Superseded => LossWritten::Superseded,
        })
    }

    /// A numbered lease always has a positive fence. An admission in between is stale even when
    /// the original observation had no lease.
    // formal: core — Replace the row under its original fence and status, and read the fence only after a miss. | MongoDB driver | The filter and the fence read have their own rules. | sandbox_storage::runtime_loss::rules::loss_replacement
    pub async fn guarded_recovery_replacement(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        predicate: Document,
        change: Vec<Document>,
    ) -> Result<FenceCheck, GuardedWriteError> {
        let (id, status) = (current.id.as_str(), current.status.as_str());
        let fence = current.operation_lease().map(|lease| lease.op_fence);
        let filter = lifecycle_admission_filter(id, fence, status, predicate)?;
        let rows = self.sandboxes();
        let written = rows
            .update_one(query(filter), change)
            .session(&mut *session)
            .await?;
        let mut end = loss_replacement(written.matched_count, None);
        if matches!(end, LossReplacement::ReadFence) {
            let observed = check_fence(&rows, session, id, fence.unwrap_or(0)).await?;
            let stale = matches!(observed, FenceCheck::StaleFence);
            end = loss_replacement(written.matched_count, Some(stale));
        }
        Ok(fence_check(end))
    }
}

// formal: blocked — Give the end of the write in the words of the guarded writes. | Rust enum | One word for each end. | runtime_loss::a_missed_write_names_the_fence_that_it_met
fn fence_check(end: LossReplacement) -> FenceCheck {
    match end {
        LossReplacement::Stored => FenceCheck::Current,
        LossReplacement::Stale => FenceCheck::StaleFence,
        LossReplacement::ReadFence | LossReplacement::Superseded => FenceCheck::Superseded,
    }
}

// formal: blocked — Read what a loss needs to know about the revive in flight. | Layer 2 records | No choice here. A Home without a kept native claim has none. | runtime_loss::only_a_kept_native_claim_makes_a_retained_revive
fn revive_facts(sandbox: &Sandbox, request: &SandboxRuntimeLossRequest) -> ReviveFacts {
    let home = sandbox.lifecycle.home.as_ref();
    ReviveFacts {
        in_flight: revive_lease(sandbox).is_some(),
        retains_runtime: request.retain_runtime,
        suspended: sandbox.lifecycle.suspended_runtime.is_some(),
        native_claim: home.is_some_and(|home| home.retained_native_claim().is_some()),
    }
}

// formal: core — Find the revive that is in flight. | Layer 2 records | The operation names its own kind. | sandbox_storage::runtime_loss::rules::revive_in_flight
fn revive_lease(sandbox: &Sandbox) -> Option<&ActiveOpLease> {
    let operation = sandbox.in_flight_operation();
    revive_in_flight(operation.map(|lease| (lease.op_kind, lease)))
}

// formal: core — Give the lease of a revive that keeps the suspended runtime. | Layer 2 records | Any other revive has no such lease. | sandbox_storage::runtime_loss::rules::loss_revive
pub fn native_revive_lease<'a>(
    sandbox: &'a Sandbox,
    request: &SandboxRuntimeLossRequest,
) -> Option<&'a ActiveOpLease> {
    match loss_revive(revive_facts(sandbox, request)) {
        LossRevive::Retained => revive_lease(sandbox),
        LossRevive::Direct | LossRevive::None => None,
    }
}

// formal: core — Build the replacement of the row and the fields that it clears. | BSON expression builder | The work lease keeps its own rules. | sandbox_storage::runtime_loss::rules::loss_marks
fn loss_change(
    schema: LossSchema,
    write: &LossWrite<'_>,
    owner_epoch: impl Fn(&Document) -> Result<u64, ApplyError>,
    retained_revive: impl Fn(
        &Document,
        &Sandbox,
        &Sandbox,
        &ActiveOpLease,
        u64,
    ) -> Result<Document, ApplyError>,
) -> Result<LossChange, ApplyError> {
    let mut fields = replaced_fields(schema, write)?;
    let revive = revive_lease(write.next);
    let marks = loss_marks(
        revive.is_some(),
        write.image.is_some(),
        write.retirement.is_some(),
    )
    .ok_or_else(|| corrupt("recovery operation is absent".into()))?;
    if let (Some(image), Some(lease)) = (write.image, revive) {
        let image = doc! { "operation_id": &lease.op_id, "image": image };
        fields.insert(schema.image, image);
    }
    let admission = revive_fields(write, owner_epoch, retained_revive)?;
    fields.extend(admission.clone().unwrap_or_default());
    let mut stages = replacement(fields, OWN_RUNTIME_VERSIONS);
    let cleared = [
        (marks.revives, schema.reset.to_vec()),
        (marks.clears_image, vec![schema.image]),
        (marks.retires, vec![ACTION_FIELD, schema.observation]),
    ];
    let cleared = cleared.into_iter().filter(|(clears, _)| *clears);
    stages.extend(cleared.map(|(_, names)| doc! { "$unset": names }));
    Ok(LossChange {
        marks,
        admission,
        stages,
    })
}

// formal: core — Encode the new row, and its operation lease only when that changed. | Layer 2 records and BSON | A revive that this write admits sets its lease afterwards. | sandbox_storage::runtime_loss::rules::lease_column
fn replaced_fields(schema: LossSchema, write: &LossWrite<'_>) -> Result<Document, ApplyError> {
    let mut fields =
        sandbox_replacement_fields(write.next, schema.row).map_err(ApplyError::Domain)?;
    let (current, next) = (
        write.current.operation_lease(),
        write.next.operation_lease(),
    );
    if let LeaseColumn::Set(lease) = lease_column(current, next, ActiveOpLease::eq) {
        fields.insert("op_lease", encoded(&lease)?);
    }
    Ok(fields)
}

// formal: core — Read the fields of the revive in flight, if there is one. | The caller's revive projection | A retained revive is projected by its owner. | sandbox_storage::runtime_loss::rules::loss_revive
fn revive_fields(
    write: &LossWrite<'_>,
    owner_epoch: impl Fn(&Document) -> Result<u64, ApplyError>,
    retained_revive: impl Fn(
        &Document,
        &Sandbox,
        &Sandbox,
        &ActiveOpLease,
        u64,
    ) -> Result<Document, ApplyError>,
) -> Result<Option<Document>, ApplyError> {
    let (row, next) = (write.row, write.next);
    let kind = loss_revive(revive_facts(next, write.request));
    let Some(lease) = revive_lease(next) else {
        return Ok(None);
    };
    match kind {
        LossRevive::None => Ok(None),
        LossRevive::Retained => {
            let epoch = owner_epoch(row)?;
            let mut fields = retained_revive(row, write.current, next, lease, epoch)?;
            fields.insert("op_lease", encoded(lease)?);
            Ok(Some(fields))
        }
        LossRevive::Direct => {
            require_own_shard(row, next)?;
            let epoch = signed(owner_epoch(row)?, "owner epoch").map_err(corrupt)?;
            direct_revive_fields(next, lease, epoch).map(Some)
        }
    }
}

// formal: core — Refuse a row whose stored shard is not the shard of its identity. | BSON | A null shard counts as missing. | sandbox_storage::agent_records::rules::stored_shard_matches
fn require_own_shard(row: &Document, next: &Sandbox) -> Result<(), ApplyError> {
    let stored = match row.get("shard_id") {
        None | Some(Bson::Null) => StoredShard::Missing,
        Some(Bson::Int32(shard)) => StoredShard::Narrow(*shard),
        Some(Bson::Int64(shard)) => StoredShard::Wide(*shard),
        Some(_) => StoredShard::Other,
    };
    let own = layer2_core::sandbox_shard_id(next.id.as_str());
    if !stored_shard_matches(stored, own) {
        return Err(corrupt("Sandbox shard disagrees with its identity".into()));
    }
    Ok(())
}

// formal: core — Give a direct revive the fields by which a worker finds and takes it. | BSON | The target is the allocation of this Sandbox. | sandbox_storage::runtime_loss::rules::direct_revive
fn direct_revive_fields(
    next: &Sandbox,
    lease: &ActiveOpLease,
    epoch: i64,
) -> Result<Document, ApplyError> {
    let generation = next.lifecycle.runtime_generation_high_water;
    let generation = signed(generation, "runtime generation").map_err(corrupt)?;
    let home = next.lifecycle.home.as_ref();
    let kept = home.map(|home| (home.released, home.receipt.is_some()));
    let target = direct_revive(epoch, kept);
    let claim = home
        .filter(|_| target.names_claim)
        .and_then(|home| home.retained_native_claim())
        .map(|claim| doc! { "uid": &claim.uid, "resource_version": &claim.resource_version });
    Ok(doc! {
        "op_lease": encoded(lease)?,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(next.id.as_str())),
        "owner_epoch": target.epoch,
        "runtime_generation": generation,
        "op_attempt": 0_i64,
        "op_quiescence_target": {
            "kind": "allocation",
            "allocation_id": next.id.as_str(),
            "claim": claim,
            "controller": Bson::Null,
        },
    })
}

// formal: blocked — Name a stored field in a filter, so that only the same stored form matches. | BSON | One filter for each stored form. | runtime_loss::the_write_matches_only_the_row_that_was_read
fn stored_form(stored: Option<&Bson>) -> Bson {
    match stored {
        Some(Bson::Null) => Bson::Document(doc! { "$type": "null" }),
        Some(value) => value.clone(),
        None => Bson::Document(doc! { "$exists": false }),
    }
}

/// The fence and the status are added by the guarded write itself.
// formal: blocked — Bind the write to the row that was read. | BSON | No choice here. The mark of a revive also binds the owner epoch. | runtime_loss::the_write_matches_only_the_row_that_was_read
fn loss_predicate(write: &LossWrite<'_>, marks: LossMarks) -> Result<Document, ApplyError> {
    let revision = signed(write.expected_revision, "runtime-loss Sandbox revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let runtime = encoded(&write.request.expected_runtime)?;
    let last_seq = signed(write.last_seq, "runtime-loss Sandbox event sequence")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    let mut predicate = doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        ACTION_FIELD: stored_form(write.retirement.as_ref()),
        "revision": revision,
        "op_lease": stored_form(write.row.get("op_lease")),
        "record.runtime": runtime,
        "last_seq": last_seq,
    };
    if marks.revives {
        let epoch = write.row.get("owner_epoch").cloned();
        predicate.insert("owner_epoch", epoch.unwrap_or(Bson::Null));
    }
    Ok(predicate)
}

/// The record is compared by the caller, which knows the fields that may change after the write.
// formal: core — Confirm the revive that a write admitted from the stored row. | BSON | The rule needs every admitted field. | sandbox_storage::runtime_loss::rules::revive_confirmed
pub fn revive_admission_stored(
    admission: Option<&Document>,
    row: Option<&Document>,
    reset: &[&str],
) -> bool {
    let observed = row.zip(admission).map(|(row, admission)| {
        let fields = admission.iter().map(|(name, value)| AdmittedField {
            name,
            stored: row.get(name).map(|stored| stored == value),
        });
        let reset_present = reset.iter().map(|name| row.contains_key(*name));
        (
            fields.collect::<Vec<_>>(),
            reset_present.collect::<Vec<_>>(),
        )
    });
    let row = observed.as_ref().map(|(fields, reset_present)| ReviveRow {
        fields,
        reset_present,
    });
    revive_confirmed(admission.is_some(), row)
}
