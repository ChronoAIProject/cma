//! The parent write and debt records share the caller's MongoDB transaction.

use std::time::Duration;

use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::sandbox_transactions::retirement_seal::rules::{
    retirement_home_release_expected, RetirementDebtIdentity, RetirementSealIdentity,
};
use cma_core_store::sandbox_transactions::retirement_seal::{
    authorizes_retirement_credential, decode_retirement_origin_fence, decode_retirement_parent,
    read_retirement_parent, read_retirement_seal, read_retirement_snapshot,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::Document;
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

const SEAL: &str = "retirement_seal";

pub(in crate::store) struct Seal {
    pub receipt: RetirementReceipt,
    debts: ExpectedDebtGroups,
}

pub(in crate::store) use cma_core_store::sandbox_transactions::retirement_seal::RetirementParent as Parent;

// formal: no decision — Read the original parent through the application decoder.
pub(in crate::store) async fn load_parent(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
) -> Result<Option<Parent>, ApplyError> {
    read_retirement_parent(
        &store.sandboxes,
        tx,
        sandbox_id,
        owner,
        crate::store::sandboxes::read_sandbox,
    )
    .await
}

/// Read the parent and everything that its seal needs in one aggregate.
// formal: no decision — Name the collections of this store and supply its decoder.
pub(super) async fn load_for_seal(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    claim: Option<&layer2_core::OperationClaim>,
) -> Result<Option<(Parent, RetirePrefetch)>, ApplyError> {
    let names = RetirementPrefetchNames {
        issuance: crate::store::sandbox_credentials::issuance::COLLECTION,
        credentials: crate::store::sandbox_credentials::SANDBOX_CREDENTIALS,
        credential_projection:
            cma_core_store::retired_credentials::identity::retirement_material_projection(),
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
    let decode = |row| decode_retirement_parent(row, crate::store::sandboxes::read_sandbox);
    store
        .core()
        .load_retirement_prefetch(&names, request, decode, tx)
        .await
}

// formal: no decision — Read the origin from the same stored parent and its current lease.
pub(in crate::store) fn retirement_origin_fence(
    row: &Document,
    lease: &ActiveOpLease,
) -> Result<u64, ApplyError> {
    decode_retirement_origin_fence(row, lease.op_fence)
}

impl Seal {
    // formal: blocked — Compare the original release key and fence with the complete Home group. | SHA-256 key derivation | Decided by cma_core_store::sandbox_transactions::retirement_seal::rules::retirement_home_release_expected. | store::sandbox_transactions::atomic_retire::home_release_tests::only_the_sealed_home_release_is_owned
    pub(in crate::store) fn owns_home_release(&self) -> bool {
        let fence = self.receipt.op_fence;
        let key = origin(&self.receipt, fence)
            .debt_key(layer2_core::CompensationDebtKind::HomeStorageRelease);
        retirement_home_release_expected(&self.debts, &key, fence)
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

    // formal: no decision — Supply the stored debt identity and its origin to the seal reader.
    pub(in crate::store) fn authorizes_credential_debt(
        &self,
        row: &Document,
        debt: &super::super::outbox_debts::DebtCandidate,
    ) -> bool {
        let candidate = RetirementDebtIdentity {
            key: &debt.debt_key,
            kind: debt.kind,
            fence: debt.origin_fence,
        };
        let origin = debt.origin.as_ref().map(|origin| RetirementSealIdentity {
            sandbox: origin.sandbox_id.as_str(),
            owner: origin.owner_id.as_str(),
            operation: &origin.op_id,
            fence: origin.op_fence,
        });
        authorizes_retirement_credential(row, &self.debts, &self.receipt, candidate, origin)
    }

    pub(in crate::store) fn read_snapshot(
        row: &Document,
    ) -> Result<(layer2_core::sandbox::Sandbox, ActiveOpLease, Self), SandboxStoreError> {
        let (sandbox, lease, receipt, debts) = read_retirement_snapshot(
            row,
            crate::store::sandboxes::read_sandbox,
            |receipt, debts, fence| validate_expected_debts(&origin(receipt, fence), debts),
        )?;
        Ok((sandbox, lease, Self { receipt, debts }))
    }

    // formal: no decision — Return the decoded and validated receipt and expected debts.
    pub(in crate::store) fn read(
        row: &Document,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        lease: &ActiveOpLease,
    ) -> Result<Seal, ApplyError> {
        let (receipt, debts) =
            read_retirement_seal(row, sandbox_id, owner, lease, |receipt, debts| {
                validate_expected_debts(&origin(receipt, lease.op_fence), debts)
            })?;
        Ok(Seal { receipt, debts })
    }
}

mod admission_calls;
mod finish_calls;
#[cfg(test)]
mod home_release_tests;
#[cfg(test)]
mod machine_retirement_tests;
pub(in crate::store) mod operator_recovery;
mod publication_calls;
pub(in crate::store) use admission_calls::{
    seal_in_transaction, seal_in_transaction_with_claim, seal_in_transaction_with_sandbox,
};
use cma_core_store::sandbox_storage::retirement_prefetch::RetirementPrefetchNames;
pub(in crate::store) use cma_core_store::sandbox_storage::retirement_prefetch::{
    RetirePrefetch, RetirementPrefetchRequest,
};
pub(in crate::store) use finish_calls::finish_seal;
pub(in crate::store) use publication_calls::publish_in_transaction;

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
