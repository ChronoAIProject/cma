//! The parent write and debt records share the caller's MongoDB transaction.

use std::time::Duration;

use cma_am_mongo_primitives::guarded::{
    check_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use cma_core_store::outbox_settlement_rules::{
    retirement_pool_debt_cursor, PoolDebtCursorAction, PoolDebtCursorObservation,
};
use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
    origin_fence, retirement_finality_action, retirement_publication_source,
    retirement_seal_action, retirement_terminal_action, retirement_write, RetirementFence,
    RetirementFinality, RetirementFinalityAction, RetirementIdentity, RetirementPublicationSource,
    RetirementSealAction, RetirementSealObservation, RetirementSealPrefix,
    RetirementTerminalAction, RetirementTerminalStage,
};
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
use crate::store::outbox_debts::{DebtResource, DebtWriter, ExpectedDebtGroups, Origin};
pub(in crate::store) use crate::store::retirement_archive::retirement_allows_removal;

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
        retire_prefetch::load_for_seal(store, tx, sandbox_id, owner, claim).await
    }

    // formal: no decision — Supply the original field lookups and decoders to cma_core_store::retirement_parent_row::decode_retirement_parent_row and pack its result.
    pub(super) fn from_row(row: Document) -> Result<Self, ApplyError> {
        use cma_core_store::retirement_parent_row::{
            decode_retirement_parent_row, RetirementParentLease,
        };

        let (aggregate, status, revision, lease) = decode_retirement_parent_row(
            crate::store::sandboxes::read_sandbox(&row).map_err(ApplyError::Domain),
            || row.get("status"),
            |value| mongodb::bson::deserialize_from_bson(value.clone()).map_err(corrupt),
            corrupt("missing status"),
            || row.get_i64("revision").map_err(corrupt),
            || match row.get("op_lease") {
                None => RetirementParentLease::Missing,
                Some(Bson::Null) => RetirementParentLease::Null,
                Some(value) => RetirementParentLease::Stored(value),
            },
            |value| mongodb::bson::deserialize_from_bson(value.clone()).map_err(corrupt),
        )?;
        Ok(Self {
            status,
            revision,
            lease,
            row,
            aggregate,
        })
    }

    // formal: no decision — Pass the original MongoDB row to cma_core_store::retirement_archive::evidence::pending through crate::store::retirement_archive::archive_pending.
    pub(in crate::store) fn archive_pending(&self) -> Result<bool, ApplyError> {
        crate::store::retirement_archive::archive_pending(&self.row).map_err(corrupt)
    }
}

// formal: blocked — Decode the raw BSON admission fence and select the stored value or current fallback. | BSON types and integer conversion error | Preserve absence, null and negative refusals before calling the existing origin_fence rule. | retirement_origin_tests::only_an_absent_fence_uses_the_current_writer
pub(in crate::store) fn retirement_origin_fence(
    row: &Document,
    lease: &ActiveOpLease,
) -> Result<u64, ApplyError> {
    let stored = match row
        .get_document("op_lease")
        .map_err(corrupt)?
        .get("admitted_fence")
    {
        None => None,
        Some(Bson::Int64(fence)) => Some(u64::try_from(*fence).map_err(corrupt)?),
        Some(Bson::Int32(fence)) => Some(u64::try_from(*fence).map_err(corrupt)?),
        Some(_) => return Err(corrupt("retirement admission fence is invalid")),
    };
    Ok(origin_fence(stored, lease.op_fence))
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

    // formal: no decision — Supply the decoded seal and each reached original BSON observation to cma_operation_runner::fenced_timeout::retire_sandbox_rules::retirement_seal_action; validate the selected debt groups with crate::store::native_retirement_action::validate_expected_debts.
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
        let mut observed = RetirementSealObservation {
            prefix: RetirementSealPrefix {
                receipt: RetirementIdentity {
                    sandbox: seal.receipt.sandbox_id.as_str(),
                    owner: seal.receipt.owner.as_str(),
                    operation: &seal.receipt.op_id,
                    write_fence: seal.receipt.op_fence,
                },
                parent: RetirementIdentity {
                    sandbox: sandbox_id.as_str(),
                    owner: owner.as_str(),
                    operation: &lease.op_id,
                    write_fence: lease.op_fence,
                },
                kind: lease.op_kind,
            },
            origin: None,
            slot_released: None,
        };
        loop {
            match retirement_seal_action(observed.clone()) {
                RetirementSealAction::Refused => {
                    return Err(corrupt("retirement seal lineage disagrees"))
                }
                RetirementSealAction::ReadOrigin => {
                    observed.origin = Some(retirement_origin_fence(row, lease)?);
                }
                RetirementSealAction::ReadSlotRelease => {
                    observed.slot_released = Some(row.get_bool("owner_slot_released"));
                }
                RetirementSealAction::ReadExpectedDebts => break,
            }
        }
        validate_expected_debts(&origin(&seal.receipt, lease.op_fence), &seal.debts)?;
        Ok(seal)
    }
}

mod admission;
mod finish;
mod merged_finish;
pub(in crate::store) mod operator_recovery;
pub(in crate::store) mod retire_prefetch;
pub(in crate::store) use admission::{
    prepare_seal, prepare_seal_with_claim, seal_in_transaction, seal_in_transaction_with_claim,
    seal_in_transaction_with_sandbox, PendingSeal, PreparedSeal,
};
pub(in crate::store) use finish::{finish_seal, finish_seal_with_claim};
pub(in crate::store) use retire_prefetch::RetirePrefetch;

/// W46. An outbox wake is a hint to recheck MongoDB. Only the worker's durable
/// exact home release settlement qualifies as physical finality.
// formal: blocked — Carry the parent through its seal and finality reads on one transaction. | MongoDB driver and BSON | retirement_publication_source classifies the stored fence, lease and status. retirement_finality_action orders the finality reads. retirement_write plans the guarded mutation and retirement_terminal_action controls when to append the event. | sandbox::worker_tests::native_suspension_tests::retirement_tests::b5_mongo_contracts::retired_and_erasure_require_settled_debts_and_physical_finality
pub(in crate::store) async fn publish_in_transaction(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    target: &RetireTarget<'_>,
    now_ms: i64,
    retention: Duration,
) -> Result<RetirementPublication, ApplyError> {
    use RetirementPublication::{Pending, Retired, StaleFence, Superseded};
    let parent = Parent::load(store, tx, target.sandbox_id, target.owner).await?;
    let RetirementTerminalAction::CheckParent(parent) =
        retirement_terminal_action(RetirementTerminalStage::Parent(parent))
    else {
        return Ok(Superseded);
    };
    let stored_fence = check_fence(
        &store.sandboxes,
        tx,
        target.sandbox_id.as_str(),
        target.write_fence,
    )
    .await
    .map_err(guard_error)?;
    let fence = match stored_fence {
        FenceCheck::Current => RetirementFence::Current,
        FenceCheck::StaleFence => RetirementFence::Stale,
        FenceCheck::Superseded => RetirementFence::Superseded,
    };
    let source =
        retirement_publication_source(fence, parent.lease.as_ref(), parent.status, target.op_id);
    let (lease, replay) = match source {
        RetirementPublicationSource::StaleFence => return Ok(StaleFence),
        RetirementPublicationSource::Superseded => return Ok(Superseded),
        RetirementPublicationSource::Retired(lease) => (lease, true),
        RetirementPublicationSource::Retiring(lease) => (lease, false),
    };
    let seal = Seal::read(&parent.row, target.sandbox_id, target.owner, lease)?;
    if replay {
        return match retirement_terminal_action::<()>(RetirementTerminalStage::Replay(
            parent.aggregate.purge_after,
        )) {
            RetirementTerminalAction::Replay(purge_after) => Ok(Retired { purge_after }),
            _ => Err(corrupt("retirement deadline is missing")),
        };
    }

    let mut observed = RetirementFinality::default();
    loop {
        match retirement_finality_action(observed) {
            RetirementFinalityAction::Pending => return Ok(Pending),
            RetirementFinalityAction::ReadDebts => {
                observed.debts_closed = Some(seal.is_settled(store, tx, target.write_fence).await?);
            }
            RetirementFinalityAction::ReadPoolCleanup => {
                observed.pool_cleanup_pending = Some(
                    has_unsettled_pool_claim_cleanup(store, tx, target.sandbox_id, target.owner)
                        .await?,
                );
            }
            RetirementFinalityAction::ReadArchive => {
                observed.archive_pending = Some(parent.archive_pending()?);
            }
            RetirementFinalityAction::WriteRetired => break,
        }
    }

    let at = retirement_time(now_ms, Duration::ZERO).map_err(ApplyError::Domain)?;
    let purge_after = retirement_time(now_ms, retention).map_err(ApplyError::Domain)?;
    let write = retirement_write(
        target.sandbox_id.as_str(),
        target.write_fence,
        parent.revision,
        &at,
        &purge_after,
    )
    .ok_or_else(|| corrupt("retirement revision overflow"))?;
    let mut fields = doc! {
        "status": write.to.as_str(),
        "record.status": write.to.as_str(),
        "revision": write.revision,
        "record.revision": write.revision,
        "updated_at": write.at,
        "record.updated_at": write.at,
    };
    fields.extend(settled_home_fields(&parent.row, target.sandbox_id)?);
    fields.extend(doc! {
        "retired_at": write.at,
        "record.retired_at": write.at,
        "purge_after": write.purge_after,
        "record.purge_after": write.purge_after,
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
    let written = guarded_update!(
        &store.sandboxes,
        tx,
        write.sandbox,
        write.write_fence,
        write.from.as_str(),
        mutation,
    )
    .await
    .map_err(guard_error)?;
    let observed = match written {
        TransitionOutcome::Applied => RetirementFence::Current,
        TransitionOutcome::StaleFence => RetirementFence::Stale,
        TransitionOutcome::Superseded => RetirementFence::Superseded,
    };
    match retirement_terminal_action::<()>(RetirementTerminalStage::Written(observed)) {
        RetirementTerminalAction::RecordEvent => {
            let kind = SandboxEventKind::StatusChanged {
                from: write.from,
                to: write.to,
            };
            append_in_transaction(store, tx, target.sandbox_id, at, kind).await?;
        }
        RetirementTerminalAction::StaleFence => return Ok(StaleFence),
        _ => return Ok(Superseded),
    }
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

// formal: blocked — Read the scoped pool debt cursor and settle each actual row on the same session. | async MongoDB cursor and reference reads | retirement_pool_debt_cursor selects the exact row, next read, pending, exhaustion or original error. | store::native_retirement_action::capture::tests::pool_claim_cleanup::retirement_preempts_guard_pending_pool_claim_and_preserves_adopted_receipt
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
    let mut action = PoolDebtCursorAction::ReadNext;
    loop {
        let observed = match action {
            PoolDebtCursorAction::ReadNext => PoolDebtCursorObservation::Next(
                rows.next(&mut *tx)
                    .await
                    .transpose()
                    .map_err(ApplyError::Driver),
            ),
            PoolDebtCursorAction::Check(row) => PoolDebtCursorObservation::Checked(
                outbox
                    .reference_settled(tx, &row, None)
                    .await
                    .map_err(debt_writer_error),
            ),
            PoolDebtCursorAction::Pending => return Ok(true),
            PoolDebtCursorAction::Clear => return Ok(false),
            PoolDebtCursorAction::Refused(error) => return Err(error),
        };
        action = retirement_pool_debt_cursor(observed);
    }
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

#[cfg(test)]
mod retirement_origin_tests {
    use super::*;

    #[test]
    fn only_an_absent_fence_uses_the_current_writer() {
        let original = ActiveOpLease::successor(
            None,
            "retirement".into(),
            MajorOpKind::RetireSandbox,
            "original-worker".into(),
            1_000,
        )
        .unwrap();
        let lease = original.take_over("new-worker".into(), 31_000).unwrap();
        assert_eq!((lease.originating_fence(), lease.op_fence), (1, 2));
        assert_eq!(
            retirement_origin_fence(&doc! { "op_lease": {} }, &lease).unwrap(),
            2
        );
        for (stored, expected) in [
            (Bson::Int32(0), 0),
            (Bson::Int32(1), 1),
            (Bson::Int64(1), 1),
        ] {
            assert_eq!(
                retirement_origin_fence(
                    &doc! { "op_lease": { "admitted_fence": stored } },
                    &lease,
                )
                .unwrap(),
                expected
            );
        }
        for value in [
            Bson::Int32(-1),
            Bson::Int64(-1),
            Bson::Null,
            Bson::String("1".into()),
        ] {
            assert!(matches!(
                retirement_origin_fence(&doc! { "op_lease": { "admitted_fence": value } }, &lease,),
                Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
            ));
        }
    }

    #[test]
    fn seal_uses_the_exact_slot_release_lookup_before_debt_validation() {
        use crate::store::outbox_debts::{ExpectedDebtGroup, ExpectedDebtGroups};
        use layer2_core::CompensationDebtKind;

        let lease = ActiveOpLease::successor(
            None,
            "retire-fixture".into(),
            MajorOpKind::RetireSandbox,
            "worker".into(),
            1_000,
        )
        .unwrap();
        let receipt = RetirementReceipt {
            sandbox_id: SandboxId("sandbox-fixture".into()),
            owner: SubjectId("owner-fixture".into()),
            op_id: lease.op_id.clone(),
            op_fence: lease.op_fence,
            accepted_at_ms: 1_000,
        };
        let admitted = origin(&receipt, lease.op_fence);
        let no_effect = |kind| ExpectedDebtGroup::NoEffect {
            evidence_id: admitted
                .key_tree()
                .compensation_effect_key(kind, "no_effect", admitted.owner_id.as_str())
                .as_str()
                .to_owned(),
        };
        let debts = ExpectedDebtGroups {
            credential: no_effect(CompensationDebtKind::CredentialRevoke),
            channel: no_effect(CompensationDebtKind::ChannelUnbind),
            home: no_effect(CompensationDebtKind::HomeStorageRelease),
        };
        let mut row = doc! {
            (SEAL): { "receipt": mongodb::bson::serialize_to_document(&receipt).unwrap() },
            (EXPECTED_DEBTS): mongodb::bson::serialize_to_document(&debts).unwrap(),
            "op_lease": { "admitted_fence": i64::try_from(receipt.op_fence).unwrap() },
            "owner_slot_released": true,
        };
        assert!(Seal::read(&row, &receipt.sandbox_id, &receipt.owner, &lease).is_ok());
        for value in [
            Some(Bson::Boolean(false)),
            Some(Bson::Int32(1)),
            Some(Bson::Null),
            None,
        ] {
            let mut refused = row.clone();
            match value {
                Some(value) => {
                    refused.insert("owner_slot_released", value);
                }
                None => {
                    refused.remove("owner_slot_released");
                }
            }
            assert!(matches!(
                Seal::read(&refused, &receipt.sandbox_id, &receipt.owner, &lease),
                Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                    if message == "retirement seal lineage disagrees"
            ));
        }
        let mut foreign_debts = debts.clone();
        foreign_debts.home = ExpectedDebtGroup::NoEffect {
            evidence_id: "wrong".into(),
        };
        row.insert(
            EXPECTED_DEBTS,
            mongodb::bson::serialize_to_document(&foreign_debts).unwrap(),
        );
        assert!(matches!(
            Seal::read(&row, &receipt.sandbox_id, &receipt.owner, &lease),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "retirement expected debts disagree with the admitted operation"
        ));
        row.insert("owner_slot_released", Bson::Int32(1));
        assert!(matches!(
            Seal::read(&row, &receipt.sandbox_id, &receipt.owner, &lease),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "retirement seal lineage disagrees"
        ));
    }

    #[test]
    fn parent_row_mirrors_valid_bson_and_preserves_aggregate_refusal() {
        let sandbox = crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox(
            "retire-parent-fixture",
        );
        let mut row = crate::store::sandboxes::sandbox_document(&sandbox, 0).unwrap();
        row.remove("op_lease");
        for input in [row.clone(), {
            let mut null_lease = row.clone();
            null_lease.insert("op_lease", Bson::Null);
            null_lease
        }] {
            let parent = Parent::from_row(input.clone()).unwrap();
            assert_eq!(parent.status, sandbox.status);
            assert_eq!(parent.revision, i64::try_from(sandbox.revision).unwrap());
            assert!(parent.lease.is_none());
            assert_eq!(parent.row, input);
            assert!(!parent.archive_pending().unwrap());
        }
        let lease = ActiveOpLease::successor(
            None,
            "retire-numbered-parent".into(),
            MajorOpKind::RetireSandbox,
            "retire-parent-worker".into(),
            1_500,
        )
        .unwrap();
        let mut retiring = sandbox.clone();
        retiring
            .begin_retirement("1970-01-01T00:00:02Z".into(), lease.clone())
            .unwrap();
        let numbered = crate::store::sandboxes::sandbox_document(&retiring, 0).unwrap();
        let parent = Parent::from_row(numbered.clone()).unwrap();
        assert_eq!(parent.lease, Some(lease));
        assert_eq!(parent.status, SandboxStatus::Retiring);
        assert_eq!(parent.row, numbered);
        let mut malformed = row;
        malformed.insert("status", Bson::Null);
        malformed.insert("revision", Bson::String("not an integer".into()));
        malformed.insert("op_lease", Bson::String("not a lease".into()));
        let expected = match crate::store::sandboxes::read_sandbox(&malformed) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("competing malformed stored fields must refuse"),
        };
        assert!(matches!(
            Parent::from_row(malformed),
            Err(ApplyError::Domain(error)) if error.to_string() == expected
        ));
    }
}
