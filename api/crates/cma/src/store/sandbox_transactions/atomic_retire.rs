//! The parent write and debt records share the caller's MongoDB transaction.

use std::time::Duration;

use cma_core_store::guarded::{check_fence, FenceCheck, GuardedWriteError, TransitionOutcome};
use cma_core_store::guarded_update;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::Serialize;

use super::{append_in_transaction, ApplyError, MongoSandboxStore};
use crate::sandbox::native_retire::{
    retirement_time, RetireTarget, RetirementPublication, RetirementReceipt,
};

use crate::store::native_retirement_action::{
    debt_writer_error, settled_home_fields, validate_expected_debts,
};
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, ExpectedDebtGroups, GuardRef, Origin, WriterError,
};
pub(in crate::store) use crate::store::retirement_archive::retirement_allows_removal;
use cma_core_store::sandbox_transactions::operator_retirement::{
    CreateGuard, OperatorRetirementRecords,
};

impl OperatorRetirementRecords for MongoSandboxStore {
    fn readable_versions(&self) -> Document {
        crate::store::work_schema::versions()
    }

    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        crate::store::sandboxes::read_sandbox(row)
    }

    fn has_retirement_action(&self, row: &Document) -> Result<bool, SandboxStoreError> {
        crate::store::native_retirement_action::action_from(row).map(|action| action.is_some())
    }

    fn has_detached_authority(&self, row: &Document) -> bool {
        row.contains_key(crate::store::warm_pools_v2::detached_home::DETACHED_AUTHORITY)
    }

    fn create_guard<'a>(
        &'a self,
        session: &'a mut ClientSession,
        current: &'a Sandbox,
        create: &'a ActiveOpLease,
    ) -> futures_util::future::BoxFuture<'a, mongodb::error::Result<CreateGuard>> {
        let origin = Origin {
            resource: DebtResource::Sandbox(current.id.clone()),
            sandbox_id: current.id.clone(),
            owner_id: current.owner.clone(),
            op_id: create.op_id.clone(),
            op_fence: create.originating_fence(),
            write_fence: create.op_fence,
        };
        let guard = GuardRef {
            debt_key: origin.debt_key(layer2_core::CompensationDebtKind::CredentialRevoke),
            mint_key: origin.key_tree().credential_issuance_key(),
            origin,
        };
        Box::pin(async move {
            match self.outbox_debts().read_guard(session, &guard).await {
                Ok(row) => Ok(CreateGuard::Stored {
                    debt_key: guard.debt_key,
                    row,
                }),
                Err(WriterError::Missing) => Ok(CreateGuard::Missing),
                Err(WriterError::Mongo(error)) => Err(error),
                Err(_) => Ok(CreateGuard::Refused),
            }
        })
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn check_operator_retirement(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        self.core()
            .check_operator_retirement(self, session, expected)
            .await
    }
}

const SEAL: &str = "retirement_seal";
const EXPECTED_DEBTS: &str = "retirement_expected_debt_groups";
const SLOT_RELEASE_ORIGIN: &str = "owner_slot_release_origin";

pub(in crate::store) struct Seal {
    pub receipt: RetirementReceipt,
    debts: ExpectedDebtGroups,
}

pub(in crate::store) struct Parent {
    pub(in crate::store) status: SandboxStatus,
    revision: i64,
    pub(in crate::store) lease: Option<ActiveOpLease>,
    pub(in crate::store) row: Document,
    pub(in crate::store) aggregate: Sandbox,
}

impl Parent {
    pub(in crate::store) async fn load(
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
    ) -> Result<Option<Self>, ApplyError> {
        let Some(row) = store
            .sandboxes
            .find_one(doc! { "_id": sandbox_id.as_str(), "owner": owner.as_str() })
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        Self::from_row(row).map(Some)
    }

    pub(super) async fn load_for_seal_with_claim(
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        claim: Option<&layer2_core::OperationClaim>,
    ) -> Result<Option<(Self, RetirePrefetch)>, ApplyError> {
        let names = RetirementPrefetchNames {
            issuance: crate::store::sandbox_credentials::issuance::COLLECTION,
            credentials: crate::store::sandbox_credentials::SANDBOX_CREDENTIALS,
            credential_projection:
                crate::store::sandbox_credentials::retirement_identity::retirement_material_projection(),
            revocations: crate::store::sandbox_credentials::SANDBOX_CREDENTIAL_REVOCATIONS,
            account_deletions: crate::store::account_deletions::RECORDS,
            model_budgets: crate::store::budget::COLLECTION,
            bindings: crate::store::bindings::BINDINGS,
            usage: crate::store::sandbox_usage::STATES,
        };
        let request = RetirementPrefetchRequest {
            sandbox_id,
            owner,
            claim,
            segmented: store.segment_logs.observed(),
            active_proofs: store.active_log_proofs,
        };
        store
            .core()
            .load_retirement_prefetch(&names, request, Self::from_row, tx)
            .await
    }

    pub(super) fn from_row(row: Document) -> Result<Self, ApplyError> {
        let aggregate = crate::store::sandboxes::read_sandbox(&row).map_err(ApplyError::Domain)?;
        let status = row.get("status").ok_or_else(|| corrupt("missing status"))?;
        Ok(Self {
            status: mongodb::bson::deserialize_from_bson(status.clone()).map_err(corrupt)?,
            revision: row.get_i64("revision").map_err(corrupt)?,
            lease: row
                .get("op_lease")
                .filter(|value| **value != Bson::Null)
                .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
                .transpose()
                .map_err(corrupt)?,
            row,
            aggregate,
        })
    }

    pub(in crate::store) fn archive_pending(&self) -> Result<bool, ApplyError> {
        crate::store::retirement_archive::archive_pending(&self.row).map_err(corrupt)
    }
}

pub(in crate::store) fn retirement_origin_fence(
    row: &Document,
    lease: &ActiveOpLease,
) -> Result<u64, ApplyError> {
    match row
        .get_document("op_lease")
        .map_err(corrupt)?
        .get("admitted_fence")
    {
        None => Ok(lease.op_fence),
        Some(Bson::Int64(fence)) => u64::try_from(*fence).map_err(corrupt),
        Some(Bson::Int32(fence)) => u64::try_from(*fence).map_err(corrupt),
        Some(_) => Err(corrupt("retirement admission fence is invalid")),
    }
}

impl Seal {
    pub(in crate::store) fn owns_home_release(&self) -> bool {
        use crate::store::outbox_debts::ExpectedDebtGroup;
        use layer2_core::CompensationDebtKind::HomeStorageRelease;
        let fence = self.receipt.op_fence;
        let key = origin(&self.receipt, fence).debt_key(HomeStorageRelease);
        matches!(&self.debts.home, ExpectedDebtGroup::Debts { debts } if debts.iter().any(|debt| {
            debt.kind == HomeStorageRelease && debt.origin_fence == fence && debt.key == key
        }))
    }

    pub(in crate::store) async fn is_settled(
        &self,
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        write_fence: u64,
    ) -> Result<bool, ApplyError> {
        Ok(store
            .outbox_debts()
            .settled_for_fence(tx, &origin(&self.receipt, write_fence), &self.debts)
            .await
            .map_err(debt_writer_error)?
            .is_closed())
    }

    pub(in crate::store) fn authorizes_credential_debt(
        &self,
        row: &Document,
        debt: &super::super::outbox_debts::DebtCandidate,
    ) -> bool {
        use super::super::outbox_debts::ExpectedDebtGroup;

        if matches!(&self.debts.credential, ExpectedDebtGroup::Debts { debts } if debts.iter().any(|reference| {
            reference.key == debt.debt_key
                && reference.kind == debt.kind
                && Some(reference.origin_fence) == debt.origin_fence
        })) {
            return true;
        }
        debt.origin.as_ref().is_some_and(|origin| {
            origin.sandbox_id == self.receipt.sandbox_id
                && origin.owner_id == self.receipt.owner
                && origin.op_id == self.receipt.op_id
                && origin.op_fence == self.receipt.op_fence
        }) && row
            .get_array("retirement_credential_supplement_keys")
            .is_ok_and(|keys| {
                keys.iter()
                    .any(|key| key.as_str() == Some(debt.debt_key.as_str()))
            })
    }

    pub(in crate::store) fn read_snapshot(
        row: &Document,
    ) -> Result<(layer2_core::sandbox::Sandbox, ActiveOpLease, Self), SandboxStoreError> {
        let invalid = || SandboxStoreError::Corrupt("invalid retirement lease".into());
        let sandbox = crate::store::sandboxes::read_sandbox(row)?;
        let lease = mongodb::bson::deserialize_from_document(
            row.get_document("op_lease").map_err(|_| invalid())?.clone(),
        )
        .map_err(|_| invalid())?;
        let seal =
            Self::read(row, &sandbox.id, &sandbox.owner, &lease).map_err(|error| match error {
                ApplyError::Domain(error) => error,
                ApplyError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
            })?;
        Ok((sandbox, lease, seal))
    }

    pub(in crate::store) fn read(
        row: &Document,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        lease: &ActiveOpLease,
    ) -> Result<Seal, ApplyError> {
        let receipt = row
            .get_document(SEAL)
            .and_then(|seal| seal.get_document("receipt"))
            .map_err(corrupt)?;
        let debts = row.get_document(EXPECTED_DEBTS).map_err(corrupt)?;
        let seal = Seal {
            receipt: mongodb::bson::deserialize_from_document(receipt.clone()).map_err(corrupt)?,
            debts: mongodb::bson::deserialize_from_document(debts.clone()).map_err(corrupt)?,
        };
        if seal.receipt.sandbox_id != *sandbox_id
            || seal.receipt.owner != *owner
            || lease.op_kind != MajorOpKind::RetireSandbox
            || seal.receipt.op_id != lease.op_id
            || !(1..=lease.op_fence).contains(&seal.receipt.op_fence)
            || seal.receipt.op_fence != retirement_origin_fence(row, lease)?
            || row.get_bool("owner_slot_released").ok() != Some(true)
        {
            return Err(corrupt("retirement seal lineage disagrees"));
        }
        validate_expected_debts(&origin(&seal.receipt, lease.op_fence), &seal.debts)?;
        Ok(seal)
    }
}

mod admission;
mod finish;
#[cfg(test)]
mod machine_retirement_tests;
mod merged_finish;
pub(in crate::store) mod operator_recovery;
pub(in crate::store) use admission::{
    prepare_seal, prepare_seal_with_claim, seal_in_transaction, seal_in_transaction_with_claim,
    seal_in_transaction_with_sandbox, PendingSeal, PreparedSeal,
};
use cma_core_store::sandbox_storage::retirement_prefetch::RetirementPrefetchNames;
pub(in crate::store) use cma_core_store::sandbox_storage::retirement_prefetch::{
    RetirePrefetch, RetirementPrefetchRequest,
};
pub(in crate::store) use finish::{finish_seal, finish_seal_with_claim};

/// W46. An outbox wake is a hint to recheck MongoDB. Only the worker's durable
/// exact home release settlement qualifies as physical finality.
pub(in crate::store) async fn publish_in_transaction(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, ApplyError> {
    use RetirementPublication::{Pending, Retired, StaleFence, Superseded};
    let Some(parent) = Parent::load(store, tx, target.sandbox_id, target.owner).await? else {
        return Ok(Superseded);
    };
    match check_fence(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
    )
    .await
    .map_err(guard_error)?
    {
        FenceCheck::Current => {}
        FenceCheck::StaleFence => return Ok(StaleFence),
        FenceCheck::Superseded => return Ok(Superseded),
    }
    let Some(lease) = parent
        .lease
        .as_ref()
        .filter(|lease| lease.op_kind == MajorOpKind::RetireSandbox && lease.op_id == target.op_id)
    else {
        return Ok(Superseded);
    };
    if !matches!(
        parent.status,
        SandboxStatus::Retiring | SandboxStatus::Retired
    ) {
        return Ok(Superseded);
    }
    let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
    if parent.status == SandboxStatus::Retired {
        return Ok(Retired {
            purge_after: parent
                .aggregate
                .purge_after
                .ok_or_else(|| corrupt("retirement deadline is missing"))?,
        });
    }
    if !seal.is_settled(store, tx, target.write_fence).await? {
        return Ok(Pending);
    }
    if has_unsettled_pool_claim_cleanup(store, tx, target.sandbox_id, target.owner).await? {
        return Ok(Pending);
    }
    if parent.archive_pending()? {
        return Ok(Pending);
    }

    let at = retirement_time(now_ms, Duration::ZERO).map_err(ApplyError::Domain)?;
    let purge_after = retirement_time(now_ms, retention).map_err(ApplyError::Domain)?;
    let mut fields = status_fields(&parent, SandboxStatus::Retired, &at)?;
    fields.extend(settled_home_fields(&parent.row, target.sandbox_id)?);
    fields.extend(doc! {
        "retired_at": &at,
        "record.retired_at": &at,
        "purge_after": &purge_after,
        "record.purge_after": &purge_after,
        "runtime_version": Bson::Null,
        "record.credential.delivered": false,
        "record.credential.revoke_debt": Bson::Array(Vec::new()),
    });
    let mutation = doc! {
        "$set": fields,
        "$unset": {
            "record.runtime": "",
            "record.lifecycle.runtime_provision": "",
            "record.lifecycle.suspended_runtime": "",
            "record.credential.current": "",
            "record.credential.pending": "",
        },
    };
    match guarded_update!(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
        SandboxStatus::Retiring.as_str(),
        mutation,
    )
    .await
    .map_err(guard_error)?
    {
        TransitionOutcome::Applied => {}
        TransitionOutcome::StaleFence => return Ok(StaleFence),
        TransitionOutcome::Superseded => return Ok(Superseded),
    }
    append_in_transaction(
        store,
        tx,
        target.sandbox_id,
        at,
        SandboxEventKind::StatusChanged {
            from: layer2_core::sandbox::SandboxStatus::Retiring,
            to: layer2_core::sandbox::SandboxStatus::Retired,
        },
    )
    .await?;
    Ok(Retired { purge_after })
}

fn origin(receipt: &RetirementReceipt, write_fence: u64) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(receipt.sandbox_id.clone()),
        sandbox_id: receipt.sandbox_id.clone(),
        owner_id: receipt.owner.clone(),
        op_id: receipt.op_id.clone(),
        op_fence: receipt.op_fence,
        write_fence,
    }
}

async fn has_unsettled_pool_claim_cleanup(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
) -> Result<bool, ApplyError> {
    let database = store.client.database(&store.sandboxes.namespace().db);
    let mut rows = database
        .collection::<Document>("outbox_debts")
        .find(doc! {
            "sandbox_id": sandbox_id.as_str(),
            "owner_id": owner.as_str(),
            "kind": layer2_core::CompensationDebtKind::PoolClaimCleanup.as_str(),
        })
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    let outbox = store.outbox_debts();
    while let Some(row) = rows
        .next(&mut *tx)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        if !outbox
            .reference_settled(tx, &row, None)
            .await
            .map_err(debt_writer_error)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn status_fields(parent: &Parent, status: SandboxStatus, at: &str) -> Result<Document, ApplyError> {
    let revision = parent
        .revision
        .checked_add(1)
        .ok_or_else(|| corrupt("retirement revision overflow"))?;
    Ok(doc! {
        "status": status.as_str(),
        "record.status": status.as_str(),
        "revision": revision,
        "record.revision": revision,
        "updated_at": at,
        "record.updated_at": at,
    })
}

pub(super) fn build_retiring_sandbox(
    mut sandbox: Sandbox,
    lease: ActiveOpLease,
    now: &str,
) -> Result<Sandbox, ApplyError> {
    sandbox.status = layer2_core::sandbox::SandboxStatus::Retiring;
    sandbox.revision = sandbox
        .revision
        .checked_add(1)
        .ok_or_else(|| corrupt("retirement revision overflow"))?;
    sandbox.updated_at = now.to_owned();
    sandbox.failure = None;
    sandbox.work.ready_at = now.to_owned();
    sandbox.work.attempts = 0;
    sandbox.work.lease = None;
    sandbox.work.retirement_credential_recovery = None;
    sandbox.lifecycle.pending_followup_update = None;
    sandbox.lifecycle.rollback_image = None;
    sandbox.lifecycle.runtime_provision = None;
    sandbox.lifecycle.home_recovery = None;
    sandbox.lifecycle.paused_notice = None;
    sandbox.lifecycle.owner_slot_released = true;
    sandbox.lifecycle.settled_rollback_update = false;
    sandbox.hydrate_operation_lease(Some(lease));
    sandbox
        .validate()
        .map_err(|error| corrupt(format!("stored sandbox is invalid: {error}")))?;
    Ok(sandbox)
}

pub(super) fn encode(value: &impl Serialize) -> Result<Document, ApplyError> {
    mongodb::bson::serialize_to_document(value).map_err(corrupt)
}

pub(in crate::store) fn corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub(in crate::store) fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(error) => corrupt(error),
    }
}
