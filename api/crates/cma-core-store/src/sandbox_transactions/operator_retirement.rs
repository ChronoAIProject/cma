//! Check that an operator may retire this exact Sandbox.

use super::operator_retirement_rules::{
    adopted_create_rollback, create_dispatch_clear, create_guard_clear, creates_sandbox,
    operator_predecessor_clear, CreateGuardFacts, CreateRollback, GuardEvidence, MintMarker,
};
use super::ApplyError;
use crate::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

const ALLOCATION_DISPATCH: &str = "op_create_allocation_dispatch";
const HOME_DISPATCH: &str = "op_create_home_dispatch";

/// The records of other owners that this check observes on the same transaction.
pub trait OperatorRetirementRecords: Sync {
    /// The Sandbox envelope versions that the application can read.
    fn readable_versions(&self) -> Document;

    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError>;

    /// Whether the row holds a retirement action. A malformed action is an error.
    fn has_retirement_action(&self, row: &Document) -> Result<bool, SandboxStoreError>;

    fn has_detached_authority(&self, row: &Document) -> bool;

    /// Read the credential guard that this Create reserved for its original fence.
    fn create_guard<'a>(
        &'a self,
        session: &'a mut ClientSession,
        current: &'a Sandbox,
        create: &'a ActiveOpLease,
    ) -> BoxFuture<'a, mongodb::error::Result<CreateGuard>>;
}

/// The guard row, or why it cannot be used.
pub enum CreateGuard {
    Missing,
    Refused,
    Stored { debt_key: String, row: Document },
}

// formal: no decision — Construct the existing conflict.
fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

/// Refuse the retirement while a Create of this Sandbox still has an effect to settle.
// formal: blocked — Observe the Create dispatches and its guard, then require that nothing is left to settle. | MongoDB driver, BSON and Sandbox aggregates | Decided by sandbox_transactions::operator_retirement_rules::creates_sandbox, sandbox_transactions::operator_retirement_rules::adopted_create_rollback, sandbox_transactions::operator_retirement_rules::create_dispatch_clear and sandbox_transactions::operator_retirement_rules::create_guard_clear. | operator_retirement::an_unsettled_create_keeps_its_sandbox
pub async fn require_clear_create_effects(
    records: &impl OperatorRetirementRecords,
    session: &mut ClientSession,
    row: &Document,
    current: &Sandbox,
) -> Result<(), ApplyError> {
    let Some(create) = current
        .operation_lease()
        .filter(|lease| creates_sandbox(lease.op_kind))
    else {
        return Ok(());
    };
    let in_flight = current.in_flight_operation().is_some();
    // Once rollback fences Create, the shared seal can transfer only the
    // adopted allocation. Its inventory validates the original Claim, Home
    // and dispatch together before committing the release debt.
    let dispatch = row.get_document(ALLOCATION_DISPATCH).ok();
    let adopted_rollback = adopted_create_rollback(&CreateRollback {
        provisioning: current.status == SandboxStatus::Provisioning,
        kind: create.op_kind,
        phase: create.phase,
        detached_authority: records.has_detached_authority(row),
        dispatch_operation: dispatch.and_then(|dispatch| dispatch.get_str("op_id").ok()),
        dispatch_origin: dispatch.and_then(|dispatch| dispatch.get_i64("origin_fence").ok()),
        operation: &create.op_id,
        origin: create.originating_fence(),
    });
    let dispatched = [ALLOCATION_DISPATCH, HOME_DISPATCH]
        .iter()
        .any(|field| row.get(*field).is_some_and(|value| *value != Bson::Null));
    if !create_dispatch_clear(in_flight, adopted_rollback, dispatched) {
        return Err(conflict());
    }
    let guard = records
        .create_guard(session, current, create)
        .await
        .map_err(ApplyError::Driver)?;
    // Mint reservation writes both documents in the same transaction and
    // contends with the guarded parent write of the caller.
    let clear = create_guard_clear(&CreateGuardFacts {
        guard: match &guard {
            CreateGuard::Missing => GuardEvidence::Missing,
            CreateGuard::Refused => GuardEvidence::Refused,
            CreateGuard::Stored { debt_key, row } => GuardEvidence::Stored {
                debt_key,
                status: row.get_str("status").ok(),
                prepared: row.contains_key("prepared"),
            },
        },
        marker: match row.get("mint_dispatch_guard_key") {
            None => MintMarker::Absent,
            Some(Bson::String(key)) => MintMarker::Key(key),
            Some(_) => MintMarker::Invalid,
        },
        in_flight,
        managed_credential: current.credential.source.is_managed(),
        adopted_rollback,
    });
    if clear {
        Ok(())
    } else {
        Err(conflict())
    }
}

impl CoreStore {
    // This read and the seal share a snapshot. Any concurrent change to the
    // predecessor forces the transaction to retry against this same request.
    // formal: blocked — Read the Sandbox once and refuse any other predecessor before its Create effects. | MongoDB driver, BSON and Sandbox aggregates | Decided by sandbox_transactions::operator_retirement_rules::operator_predecessor_clear. | operator_retirement::an_unsettled_create_keeps_its_sandbox
    pub async fn check_operator_retirement(
        &self,
        records: &impl OperatorRetirementRecords,
        session: &mut ClientSession,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        let row = self
            .sandboxes()
            .find_one(doc! {
                "_id": expected.id.as_str(),
                "owner": expected.owner.as_str(),
                "document_schema_version": records.readable_versions(),
            })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let current = records.decode_sandbox(&row).map_err(ApplyError::Domain)?;
        let clear = operator_predecessor_clear(
            current == *expected,
            current.lifecycle.runtime_provision.is_some(),
            row.contains_key("channel_reuse_cleanup_execution"),
        );
        if !clear
            || records
                .has_retirement_action(&row)
                .map_err(ApplyError::Domain)?
        {
            return Err(conflict());
        }
        require_clear_create_effects(records, session, &row, &current).await
    }
}
