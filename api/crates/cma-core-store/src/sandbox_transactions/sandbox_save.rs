//! Commit one fenced Sandbox state transition with its ledger event.
//!
//! The caller's store keeps the steps of other owners. They are passed as
//! functions and run in the same session at their original place.

use super::launch_grant_repair::repair_filter;
use super::launch_repair_readback::qualify_launch_workspace;
use super::launch_repair_receipt::{LaunchRepairReceipt, CLEARED_FIELDS};
use super::operator_retirement::credential_owner;
use super::sandbox_save_rules::{
    missing_row, release_to_fence, repair_guard, revision_follows, row_is_expected, save_failure,
    staged_revive, MissingRow, RepairGuard, SaveFailure, SavedRow,
};
use super::takeover_guards::create_guard;
use super::{conflict, corrupt, ApplyError};
use crate::credit_standing::CreditPreflight;
use crate::sandbox_storage::event_append::append_error;
use crate::sandbox_storage::event_append::rules::event_sequence;
use crate::sandbox_storage::event_records::event_document;
use crate::sandbox_storage::sandbox_records::{
    sandbox_origin_fields, valid_admitted_workspace_profile,
};
use crate::work_lease_update::{replacement, OWN_RUNTIME_VERSIONS};
use crate::work_schema::envelope::query;
use crate::worktrees::rules::cas_matched_one;
use crate::{work_publication, CoreStore, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::transactions::is_duplicate_key;
use cma_kit_mongo::{signed, unsigned};
use cma_sandbox_domain::outbox_debt::GuardRef;
use futures_util::future::BoxFuture;
use layer2_core::profiles::{WorkspaceProfileRef, WorkspaceProfileSnapshot};
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::agent_io::CommandRevivalAuthorization;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    ProvisioningExecution, Sandbox, SandboxEvent, SandboxEventKind, SandboxRuntimeImageOrigin,
};
use layer3_adapter::ReleasedRuntime;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

type Saving<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;
type Origin = (&'static str, Bson, Bson);
/// Place this guard at the admission time of its operation.
pub type PutMintGuard<S, G> =
    for<'b> fn(&'b S, &'b mut ClientSession, GuardRef, i64) -> Saving<'b, G>;

/// Judge the standing of the payer of this stored Sandbox in the caller's transaction.
pub type CheckCredit<S> = for<'b> fn(
    &'b S,
    &'b mut ClientSession,
    &'b Sandbox,
    Option<&'b CreditPreflight>,
) -> Saving<'b, ()>;

/// One Sandbox with the revision that it replaces and the event of its change.
#[derive(Clone, Copy)]
pub struct SandboxSave<'a> {
    pub command_revival: Option<&'a CommandRevivalAuthorization>,
    pub released_runtime: Option<&'a ReleasedRuntime>,
    pub expected_revision: u64,
    pub sandbox: &'a Sandbox,
    pub event_at: &'a str,
    pub event: &'a SandboxEventKind,
    /// The standing of the payer as it was read before the transaction.
    pub credit: Option<&'a CreditPreflight>,
}

/// What the caller's store does for a save.
pub struct SandboxSaveCalls<'a, S, R, G> {
    pub store: &'a S,
    pub decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub encode: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    /// Refuse a save that changes the custody of an admitted retirement.
    pub preserve_custody: fn(&Document, &Sandbox, &Sandbox) -> Result<(), SandboxStoreError>,
    /// Fence the released runtime that a changed update request names.
    pub fence_release: for<'b> fn(
        &'b S,
        &'b ReleasedRuntime,
        ReleasedLane,
        &'b mut ClientSession,
    ) -> Saving<'b, ()>,
    /// Check the proof of a command and leave its receipt.
    pub fence_command:
        for<'b> fn(&'b S, &'b mut ClientSession, SandboxSave<'b>) -> Saving<'b, Option<R>>,
    /// Stage the Revive of a command and park the command behind it.
    pub stage_command_revive: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        (&'b Sandbox, &'b Document),
        &'b Sandbox,
        &'b CommandRevivalAuthorization,
    ) -> Saving<'b, ()>,
    /// Name the member that owns the Sandbox now.
    pub routed_member: fn(&S, &Sandbox) -> Result<String, SandboxStoreError>,
    pub read_profile: for<'b> fn(
        &'b S,
        &'b mut ClientSession,
        &'b WorkspaceProfileRef,
    ) -> Saving<'b, WorkspaceProfileSnapshot>,
    /// A repaired launch starts a new runtime for its payer.
    pub check_credit: CheckCredit<S>,
    /// Place the guard of a credential that a repaired launch issues.
    pub put_mint_guard: PutMintGuard<S, G>,
    /// Meter the written successor of this revision.
    pub record_usage:
        for<'b> fn(&'b S, &'b mut ClientSession, &'b SandboxEvent, u64) -> Saving<'b, ()>,
}

/// The stored event with the receipts that confirm an uncertain commit.
pub struct SavedSandbox<R, G> {
    pub event: SandboxEvent,
    pub revival: Option<R>,
    pub repair: Option<LaunchRepairReceipt<G>>,
}

impl CoreStore {
    /// Store the successor of the expected revision with its event.
    // formal: blocked — Read the row, let every owner check its part, then write the row, the event and the usage. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::sandbox_save_rules::staged_revive. | sandbox_save::a_save_stores_the_next_revision_only
    pub async fn save_sandbox_in<S: Sync, R, G>(
        &self,
        session: &mut ClientSession,
        save: SandboxSave<'_>,
        calls: SandboxSaveCalls<'_, S, R, G>,
    ) -> Result<SavedSandbox<R, G>, ApplyError> {
        let (row, current) = self
            .expected_sandbox(session, save, calls.decode, calls.preserve_custody)
            .await?;
        let sandbox = save.sandbox;
        self.require_legacy_reuse_quiescence(&current, sandbox, session)
            .await?;
        if let Some((release, lane)) = changed_request_release(&current, save) {
            (calls.fence_release)(calls.store, release, lane, session).await?;
        }
        let revival = (calls.fence_command)(calls.store, session, save).await?;
        aggregate_follows(&current, save)?;
        let previous = stored_sequence(&row)?;
        let event = SandboxEvent {
            sandbox_id: sandbox.id.clone(),
            seq: event_sequence(previous, 1)
                .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?,
            appended_at: save.event_at.to_owned(),
            kind: save.event.clone(),
        };
        if let Some(proof) = staged_revive(save.command_revival, current.status, sandbox.status) {
            (calls.stage_command_revive)(calls.store, session, (&current, &row), sandbox, proof)
                .await?;
            return Ok(SavedSandbox {
                event,
                revival,
                repair: None,
            });
        }
        let repair = self
            .write_saved_sandbox(
                session,
                save,
                (&row, &current),
                (previous, event.seq),
                &calls,
            )
            .await?;
        self.sandbox_events()
            .insert_one(event_document(&event).map_err(ApplyError::Domain)?)
            .session(&mut *session)
            .await
            .map_err(append_error)?;
        (calls.record_usage)(calls.store, session, &event, save.expected_revision).await?;
        Ok(SavedSandbox {
            event,
            revival,
            repair,
        })
    }

    /// The stored row with its Sandbox, when the save may replace it.
    // formal: blocked — Read and decode the row, then compare it with the save. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::sandbox_save_rules::revision_follows. | sandbox_save::a_save_stores_the_next_revision_only
    async fn expected_sandbox(
        &self,
        session: &mut ClientSession,
        save: SandboxSave<'_>,
        decode: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
        preserve_custody: fn(&Document, &Sandbox, &Sandbox) -> Result<(), SandboxStoreError>,
    ) -> Result<(Document, Sandbox), ApplyError> {
        let next = save.sandbox;
        if !revision_follows(save.expected_revision, next.revision) {
            return Err(conflict());
        }
        let row = self.versioned_sandbox(session, next).await?;
        let current = decode(&row).map_err(ApplyError::Domain)?;
        if !replaces_expected_row(&current, next, save.expected_revision) {
            return Err(conflict());
        }
        preserve_custody(&row, &current, next).map_err(ApplyError::Domain)?;
        current
            .validate_retirement_archive_successor(next)
            .map_err(|_| conflict())?;
        Ok((row, current))
    }

    // formal: blocked — Read the row in its schema. Without it ask whether the Sandbox exists at all. | MongoDB driver | Decided by sandbox_transactions::sandbox_save_rules::missing_row. | sandbox_save::a_row_of_another_schema_is_a_conflict
    async fn versioned_sandbox(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
    ) -> Result<Document, ApplyError> {
        let row = self
            .sandboxes()
            .find_one(query(doc! {
                "_id": sandbox.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            }))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if let Some(row) = row {
            return Ok(row);
        }
        let exists = self
            .sandboxes()
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some();
        Err(ApplyError::Domain(match missing_row(exists) {
            MissingRow::OtherSchema => SandboxStoreError::Conflict,
            MissingRow::Absent => SandboxStoreError::NotFound,
        }))
    }

    /// Replace the row under its revision, sequence and origin. A repair also
    /// takes its new lease and qualifies the Workspaces of the launch.
    // formal: blocked — Build the fields and the filter, qualify a repair, then write the row and guard its credential. | MongoDB driver and BSON | Decided by worktrees::rules::cas_matched_one. | sandbox_save::a_save_names_the_exact_row
    async fn write_saved_sandbox<S: Sync, R, G>(
        &self,
        session: &mut ClientSession,
        save: SandboxSave<'_>,
        (row, current): (&Document, &Sandbox),
        (previous, sequence): (u64, u64),
        calls: &SandboxSaveCalls<'_, S, R, G>,
    ) -> Result<Option<LaunchRepairReceipt<G>>, ApplyError> {
        let (store, sandbox) = (calls.store, save.sandbox);
        let mut fields = (calls.encode)(sandbox).map_err(ApplyError::Domain)?;
        let origin = sandbox_origin_fields(sandbox).map_err(ApplyError::Domain)?;
        fields.insert(
            "last_seq",
            signed(sequence, "sandbox event sequence").map_err(corrupt)?,
        );
        let filter = saved_row_filter(save, previous, origin)?;
        let repair = repair_filter(
            row,
            current,
            sandbox,
            (save.event_at, save.event),
            || (calls.routed_member)(store, current),
            &mut fields,
            &filter,
        )
        .map_err(ApplyError::Domain)?;
        let mut receipt = None;
        if repair.is_some() {
            qualify_launch_workspace(
                store,
                &self.workspaces(),
                session,
                row,
                current,
                sandbox,
                &mut fields,
                calls.read_profile,
                valid_admitted_workspace_profile,
            )
            .await?;
            (calls.check_credit)(store, session, current, save.credit).await?;
            receipt = Some(LaunchRepairReceipt::capture(&fields).map_err(ApplyError::Domain)?);
        }
        let mut update = replacement(fields, OWN_RUNTIME_VERSIONS);
        if receipt.is_some() {
            update.push(doc! { "$unset": CLEARED_FIELDS.to_vec() });
        }
        let advanced = self
            .sandboxes()
            .update_one(query(repair.unwrap_or(filter)), update)
            .session(&mut *session)
            .await
            .map_err(save_error)?;
        if !cas_matched_one(advanced.matched_count) {
            return Err(conflict());
        }
        match receipt {
            Some(receipt) => {
                let guard =
                    guard_repaired_launch(store, session, sandbox, calls.put_mint_guard).await?;
                Ok(Some(receipt.with_guard(guard)))
            }
            None => Ok(None),
        }
    }
}

/// Guard the credential that a repaired launch issues for its current operation.
// formal: blocked — Place the guard of the current lease, or none for a supplied credential. | MongoDB driver and Layer 2 Sandbox aggregate | Decided by sandbox_transactions::sandbox_save_rules::repair_guard. | sandbox_save::only_a_managed_credential_is_guarded
pub async fn guard_repaired_launch<S, G>(
    store: &S,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    put_guard: PutMintGuard<S, G>,
) -> Result<Option<G>, ApplyError> {
    let lease = sandbox.operation_lease();
    match repair_guard(
        credential_owner(&sandbox.credential.source),
        lease.map(|lease| (lease, lease.lease_until_ms)),
        ActiveOpLease::LEASE_DURATION.as_millis(),
    ) {
        RepairGuard::NotIssued => Ok(None),
        RepairGuard::Refused => Err(conflict()),
        RepairGuard::Placed {
            lease,
            admitted_at_ms,
        } => {
            let guard = create_guard(lease, sandbox);
            put_guard(store, session, guard, admitted_at_ms)
                .await
                .map(Some)
        }
    }
}

// formal: blocked — Borrow the revision and both origins of the two Sandboxes. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::sandbox_save_rules::row_is_expected. | sandbox_save::a_save_keeps_both_origins
pub fn replaces_expected_row(current: &Sandbox, next: &Sandbox, expected_revision: u64) -> bool {
    row_is_expected(
        &saved_row(current),
        &saved_row(next),
        expected_revision,
        |current, next| current == next,
        |current, next| current == next,
    )
}

// formal: no decision — Borrow the revision and both origins of one Sandbox.
fn saved_row(sandbox: &Sandbox) -> SavedRow<'_, Option<SandboxRuntimeImageOrigin>, Option<String>> {
    SavedRow {
        revision: sandbox.revision,
        image_origin: &sandbox.lifecycle.runtime_image_origin,
        machine_image: &sandbox.lifecycle.trigger_machine_image,
    }
}

/// The released runtime whose fence a changed update request needs.
// formal: blocked — Borrow both update requests and the managed lane of the stored Sandbox. | Layer 2 Sandbox aggregate | Decided by sandbox_transactions::sandbox_save_rules::release_to_fence. | sandbox_save::a_changed_update_request_is_fenced
pub fn changed_request_release<'a>(
    current: &Sandbox,
    save: SandboxSave<'a>,
) -> Option<(&'a ReleasedRuntime, ReleasedLane)> {
    release_to_fence(
        save.command_revival,
        current.runtime_update_request(),
        save.sandbox.runtime_update_request(),
        |current, next| current == next,
        save.released_runtime,
        current.managed_runtime_lane(),
    )
}

/// The aggregate accepts the change of its service access, recovery,
/// checkpoint, execution and generation.
// formal: blocked — Pass both Sandboxes to the five checks of the aggregate in their order. | Layer 2 Sandbox aggregate | No choice here. Each refusal is a conflict. | sandbox_save::the_aggregate_refuses_a_foreign_change
pub fn aggregate_follows(current: &Sandbox, save: SandboxSave<'_>) -> Result<(), ApplyError> {
    let next = save.sandbox;
    current
        .validate_service_access_transaction(next, save.event, save.event_at)
        .map_err(|_| conflict())?;
    current
        .validate_unpublished_recovery_save(next)
        .map_err(|_| conflict())?;
    current
        .validate_checkpoint_capture_successor(next)
        .map_err(|_| conflict())?;
    ProvisioningExecution::validate_successor(current.work.execution, next.work.execution)
        .map_err(|_| conflict())?;
    current
        .validate_runtime_generation_successor(next)
        .map_err(|_| conflict())
}

// formal: blocked — Read the stored sequence of the last event. | BSON Document | Decided by cma_kit_mongo::integer::unsigned_value. | sandbox_save::a_save_reads_its_last_sequence
pub fn stored_sequence(row: &Document) -> Result<u64, ApplyError> {
    let stored = row.get_i64("last_seq").map_err(corrupt)?;
    unsigned(stored, "sandbox event sequence").map_err(corrupt)
}

/// The one row that this save may replace, under the claims of its worker.
// formal: blocked — Name the row with its revision, sequence and origin. | BSON | No choice here. The filter holds the comparison. | sandbox_save::a_save_names_the_exact_row
pub fn saved_row_filter(
    save: SandboxSave<'_>,
    previous: u64,
    (origin_type, origin_launch_id, origin_operation_id): Origin,
) -> Result<Document, ApplyError> {
    let id = save.sandbox.id.as_str();
    let filter = doc! {
        "_id": id,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "revision": signed(save.expected_revision, "expected sandbox revision")
            .map_err(|_| conflict())?,
        "last_seq": signed(previous, "sandbox event sequence").map_err(corrupt)?,
        "origin_type": origin_type, "origin_launch_id": origin_launch_id,
        "origin_operation_id": origin_operation_id,
    };
    work_publication::sandbox(filter, id).map_err(ApplyError::Domain)
}

// formal: blocked — Name a taken unique key and keep every other driver error with its labels. | MongoDB driver error | Decided by sandbox_transactions::sandbox_save_rules::save_failure. | sandbox_save::a_taken_key_is_a_duplicate
pub(super) fn save_error(error: mongodb::error::Error) -> ApplyError {
    match save_failure(is_duplicate_key(&error)) {
        SaveFailure::Duplicate => ApplyError::Domain(SandboxStoreError::Duplicate),
        SaveFailure::Driver => ApplyError::Driver(error),
    }
}
