//! Same-session persistence for the admitted Sandbox create operation.

use std::sync::Arc;

use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use cma_operation_runner::fenced_timeout::create_home_store_rules::{
    create_home_release, create_rollback_debts, CreateBoundHome, CreateHomeRelease,
};
use cma_operation_runner::fenced_timeout::create_terminal_store_rules::create_slot_release_origin;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxHome, SandboxStatus};
use layer2_core::{sandbox_shard_id, CompensationDebtKind};
use layer3_adapter::{
    agent_sandbox::NativePoolCleanup,
    create_allocation::{AllocationRollbackJournal, CreateAllocation},
    HomeVolumeRequest,
};
use mongodb::bson::{doc, serialize_to_document, DateTime, Document};
use mongodb::ClientSession;

use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, GuardRef, HomeTarget, Op1RollbackAuthority, Op1SuccessAuthority,
    Origin, OwnerSlotReleaseOrigin, PendingIntent, WriterError,
};
use crate::store::released_runtimes::pin_first_dispatch;
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

pub(in crate::store) const CREATE_PUBLICATION_AT: &str = "op_create_publication_at";
const ALLOCATION_DISPATCH: &str = "op_create_allocation_dispatch";
pub(in crate::store) const HOME_SINGLE_SEND_ORIGIN: &str = "op_create_home_single_send_origin";
pub(in crate::store) const HOME_DISPATCH: &str = "op_create_home_dispatch";
const HOME_ACK: &str = "op_create_home_ack";
const INVALID_CREATE_AUTHORITY: &str = "invalid initial Sandbox create authority";

impl MongoSandboxStore {
    // formal: no decision — Forward the original Create operation to its journal owner.
    pub(crate) fn create_allocation_journal(
        &self,
        context: &OperationContext,
    ) -> layer3_adapter::Result<(CreateAllocation, Arc<dyn AllocationRollbackJournal>)> {
        self.core().create_allocation_journal(context)
    }
}

pub(in crate::store) fn create_admission_context(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    prepared: bool,
    warm_receiver_fence: Option<u64>,
    admitted_at: DateTime,
) -> Result<OperationContext, SandboxStoreError> {
    let bucket = sandbox_shard_id(sandbox.id.as_str());
    let member = store
        .sandbox_admission_routing()
        .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
        .and_then(|view| {
            view.owner_of(bucket)
                .map(|member| member.instance_id.clone())
        })
        .ok_or_else(|| {
            SandboxStoreError::Unavailable("Sandbox create placement is unavailable".into())
        })?;
    let kind = if prepared {
        MajorOpKind::ClaimPreparedSandbox
    } else {
        MajorOpKind::ProvisionSandbox
    };
    initial_create_context(
        sandbox,
        kind,
        member,
        warm_receiver_fence,
        admitted_at.timestamp_millis(),
    )
}

fn initial_create_context(
    sandbox: &Sandbox,
    kind: MajorOpKind,
    member: String,
    warm_receiver_fence: Option<u64>,
    admitted_at_ms: i64,
) -> Result<OperationContext, SandboxStoreError> {
    let (runtime_generation, claim) = match kind {
        MajorOpKind::ClaimPreparedSandbox => {
            let runtime_generation = sandbox
                .runtime
                .as_ref()
                .and_then(|binding| binding.provision_generation)
                .filter(|generation| *generation > 0)
                .ok_or(SandboxStoreError::Conflict)?;
            let claim = sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.retained_native_claim())
                .filter(|claim| claim.request.runtime_generation == runtime_generation)
                .ok_or(SandboxStoreError::Conflict)?;
            (
                runtime_generation,
                Some(ProviderObjectVersion {
                    uid: claim.uid.clone(),
                    resource_version: claim.resource_version.clone(),
                }),
            )
        }
        MajorOpKind::ProvisionSandbox if sandbox.runtime.is_none() => (1, None),
        _ => return Err(SandboxStoreError::Conflict),
    };
    let mut lease = ActiveOpLease::successor(
        None,
        format!("create:{}", sandbox.id),
        kind,
        member,
        admitted_at_ms,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    #[cfg(feature = "qualification-hooks")]
    if kind == MajorOpKind::ProvisionSandbox && cma_qualification::warm_pool::global().has_arms() {
        // WPv2 qualification runs (e.g. 8.1-5) arm FP1 before creating sandboxes and hold across
        // a 120s cooldown (+30s slack = 150s), exceeding the 120s production create deadline.
        let extra_ms = i64::try_from(cma_qualification::warm_pool::MAX_HOLD.as_millis())
            .map_err(|_| SandboxStoreError::Conflict)?;
        lease.deadline_at_ms = lease
            .deadline_at_ms
            .checked_add(extra_ms)
            .ok_or(SandboxStoreError::Conflict)?;
    }
    if let Some(warm_fence) = warm_receiver_fence {
        if kind != MajorOpKind::ClaimPreparedSandbox || warm_fence == 0 {
            return Err(SandboxStoreError::Conflict);
        }
        lease.op_fence = warm_fence
            .checked_add(1)
            .filter(|fence| *fence < i64::MAX as u64)
            .ok_or(SandboxStoreError::Conflict)?;
    }
    Ok(OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str()),
            claim,
            controller: None,
        },
    })
}

fn validate_initial_create_context(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    parent: &Document,
    warm_receiver_fence: Option<u64>,
    admitted_at_ms: i64,
) -> Result<(), SandboxStoreError> {
    let invalid = || SandboxStoreError::InvalidTransaction(INVALID_CREATE_AUTHORITY);
    let lease = &ctx.lease;
    let expected = initial_create_context(
        sandbox,
        lease.op_kind,
        lease.owner_member.clone(),
        warm_receiver_fence,
        admitted_at_ms,
    )
    .map_err(|_| invalid())?;
    if ctx != &expected
        || sandbox.status != SandboxStatus::Provisioning
        || parent.get_str("_id").ok() != Some(sandbox.id.as_str())
        || parent.get_str("owner").ok() != Some(sandbox.owner.as_str())
        || parent.get_str("status").ok() != Some("provisioning")
    {
        return Err(invalid());
    }
    Ok(())
}

/// Admits the parent and mint guard with the owner's existing admission
/// transaction. The caller holds the owner fence and owns the commit.
pub(in crate::store) async fn insert_create_with_guard(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    mut parent: Document,
    warm_receiver_fence: Option<u64>,
    admitted_at_ms: i64,
) -> Result<Option<GuardRef>, ApplyError> {
    validate_initial_create_context(sandbox, ctx, &parent, warm_receiver_fence, admitted_at_ms)
        .map_err(ApplyError::Domain)?;
    let invalid = || {
        ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            INVALID_CREATE_AUTHORITY,
        ))
    };
    let lease = &ctx.lease;
    if lease.op_kind == MajorOpKind::ProvisionSandbox {
        let mut image_pin = Document::new();
        pin_first_dispatch(store, &parent, sandbox, &mut image_pin).map_err(ApplyError::Domain)?;
        parent.extend(image_pin);
    }

    parent.extend(doc! {
        "op_lease": serialize_to_document(lease).map_err(|_| invalid())?,
        "shard_id": i32::from(sandbox_shard_id(sandbox.id.as_str())),
        "owner_epoch": signed(ctx.owner_epoch, "owner_epoch").map_err(|_| invalid())?,
        "runtime_generation": signed(ctx.runtime_generation, "runtime_generation")
            .map_err(|_| invalid())?,
        "op_quiescence_target": serialize_to_document(&ctx.quiescence_target)
            .map_err(|_| invalid())?,
    });
    store
        .sandboxes
        .insert_one(parent)
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?;
    if !sandbox.credential.source.is_managed() {
        return Ok(None);
    }
    let guard = create_guard(sandbox, ctx);
    store
        .outbox_debts()
        .put_guard(tx, &guard.origin, &guard.mint_key, admitted_at_ms)
        .await
        .map(Some)
        .map_err(debt_error)
}

/// Add these fields to the guarded Failed publication in the transaction
/// holding the owner admission fence.
// formal: blocked — Encode the selected original operation and fence in the owner slot release fields. | BSON and Serde | fenced_timeout::create_terminal_store_rules::create_slot_release_origin | create_dispatch_and_slot_release_keep_the_original_fence
pub(in crate::store) fn create_slot_release(
    ctx: &OperationContext,
) -> Result<Document, ApplyError> {
    let (operation, fence) = create_slot_release_origin(
        &ctx.resource,
        ctx.lease.op_kind,
        ctx.lease.phase,
        &ctx.lease.op_id,
        ctx.lease.originating_fence(),
        ctx.lease.op_fence,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let origin = OwnerSlotReleaseOrigin {
        op_id: Some(operation.to_owned()),
        op_fence: fence,
    };
    Ok(doc! {
        "owner_slot_released": true,
        "owner_slot_release_origin": serialize_to_document(&origin)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
    })
}

/// Discharge the same prepared mint after the exact guarded Active write.
pub(in crate::store) async fn settle_create_guard(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    custody: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    credential: &SandboxCredentialAuthority,
) -> Result<(), ApplyError> {
    if !sandbox.credential.source.is_managed() {
        let material = custody
            .get_in_session(&sandbox.id, 1, tx)
            .await
            .map_err(|error| {
                ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string()))
            })?;
        return match material {
            Some(material)
                if material.sandbox_id == sandbox.id
                    && material.owner == sandbox.owner
                    && material.source == sandbox.credential.source
                    && &material.authority == credential
                    && material.matches_source()
                    && material.matches_connection(sandbox) =>
            {
                Ok(())
            }
            _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        };
    }
    let prepared = custody
        .accepted_create_mint_in_session(tx, sandbox, ctx, credential)
        .await?;
    store
        .outbox_debts()
        .settle_guard(
            tx,
            &create_guard(sandbox, ctx),
            &Op1SuccessAuthority { prepared },
        )
        .await
        .map(|_| ())
        .map_err(debt_error)
}

/// Publish debts after the guarded Failed write and before the transaction
/// that settled startup commands and released the owner slot commits.
pub(in crate::store) async fn record_create_rollback_debts(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    now_ms: i64,
) -> Result<(), ApplyError> {
    let home = sandbox
        .lifecycle
        .home
        .as_deref()
        .map(|home| rollback_home(home, ctx))
        .transpose()
        .map(Option::flatten);
    let debts = create_rollback_debts(sandbox.credential.source.is_managed(), home)?;
    let writer = store.outbox_debts();
    let guard = create_guard(sandbox, ctx);
    if debts.activate_credential_guard {
        writer
            .activate_guard(tx, &guard, &Op1RollbackAuthority, now_ms)
            .await
            .map_err(debt_error)?;
    }
    if let Some(home) = debts.home {
        writer
            .upsert_pending(tx, &guard.origin, &[home], now_ms)
            .await
            .map_err(debt_error)?;
    }
    Ok(())
}

// formal: blocked — Render the cleanup intent selected from the original Home receipt, reservation and release state. | Stored Home and provider types | fenced_timeout::create_home_store_rules::create_home_release | journaled_create_retains_the_original_home_reply_after_failed_publication
fn rollback_home(
    home: &SandboxHome,
    ctx: &OperationContext,
) -> Result<Option<PendingIntent>, ApplyError> {
    let receipt = home.receipt.as_ref().map(|receipt| CreateBoundHome {
        receipt,
        storage: (&receipt.storage_reference, &receipt.storage_generation),
        member: receipt.native_authority.as_ref().map(|native| {
            (
                native.claim.sandbox_name.as_deref(),
                native.sandbox_uid.as_str(),
            )
        }),
    });
    let reservation = home
        .native_pool
        .as_deref()
        .map(|native| (native, native.cleanup.as_ref()));
    let plan = create_home_release(ctx.lease.op_kind, home.released, receipt, reservation);
    let intent = match plan {
        CreateHomeRelease::None => return Ok(None),
        CreateHomeRelease::Storage {
            receipt,
            allocation,
            uid,
        } => PendingIntent::HomeStorageRelease(Box::new(HomeTarget {
            allocation_id: allocation.to_owned(),
            allocation_uid: uid.to_owned(),
            home: home.request.clone(),
            receipt: Some(receipt.clone()),
        })),
        CreateHomeRelease::Dispatched => home_dispatch::outstanding_debt(ctx, &home.request),
        CreateHomeRelease::Reservation(native) => {
            PendingIntent::HomeReservationRelease(Box::new(NativePoolCleanup {
                request: native.request.clone(),
                claim: native.claim.clone(),
                members: Vec::new(),
            }))
        }
        CreateHomeRelease::RetainedCleanup(cleanup) => {
            PendingIntent::HomeReservationRelease(Box::new(cleanup.clone()))
        }
        CreateHomeRelease::MissingMember => {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "create rollback native home lacks its member identity".into(),
            )));
        }
        CreateHomeRelease::MissingAuthority => {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "create rollback home lacks its allocation authority".into(),
            )));
        }
    };
    Ok(Some(intent))
}

fn create_guard(sandbox: &Sandbox, ctx: &OperationContext) -> GuardRef {
    let origin = Origin {
        resource: DebtResource::Sandbox(sandbox.id.clone()),
        sandbox_id: sandbox.id.clone(),
        owner_id: sandbox.owner.clone(),
        op_id: ctx.lease.op_id.clone(),
        op_fence: ctx.lease.originating_fence(),
        write_fence: ctx.lease.op_fence,
    };
    GuardRef {
        debt_key: origin.debt_key(CompensationDebtKind::CredentialRevoke),
        mint_key: ctx.keys().credential_issuance_key(),
        origin,
    }
}

fn debt_error(error: WriterError) -> ApplyError {
    match error {
        WriterError::Mongo(error) => ApplyError::Driver(error),
        WriterError::StaleFence | WriterError::Superseded => {
            ApplyError::Domain(SandboxStoreError::Conflict)
        }
        error => ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())),
    }
}

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn create_credential_custody_fixture(&self) -> MongoSandboxCredentialStore {
        use base64::Engine as _;

        let key = base64::engine::general_purpose::STANDARD.encode([23; 32]);
        let key = crate::store::AuthEncryptionKey::from_base64(&key).unwrap();
        MongoSandboxCredentialStore::open(
            &self.client,
            &self.sandboxes.namespace().db,
            "create-fixture",
            &key,
        )
        .await
        .unwrap()
    }
}

#[path = "atomic_create/home_dispatch.rs"]
mod home_dispatch;
#[path = "atomic_create/progress.rs"]
mod progress;
pub(crate) use home_dispatch::HomeDispatch;
pub(in crate::store) use home_dispatch::{home_dispatch_matches, single_home_dispatch};
#[path = "atomic_create/receiver.rs"]
mod receiver;
#[path = "atomic_create/terminal.rs"]
mod terminal;
#[path = "atomic_create/terminal_replay.rs"]
mod terminal_replay;

#[cfg(test)]
pub(in crate::store) use progress::retirement_slot_release;
pub(in crate::store) use cma_core_store::create_rollback::create_allocation_dispatch::{
    allocation_marker, cold_allocation_dispatch, cold_allocation_dispatch_forms,
    journaled_cold_allocation_dispatch,
};
pub(in crate::store) use progress::{
    cold_home_dispatch, create_publication_at, matches_prepared_workspace,
    matches_unpublished_prepared_agent,
    read_prepared_publication_agent, settle_create_work,
};

pub(in crate::store) fn prepared_workspace_predecessor(ctx: &OperationContext) -> u64 {
    // Current admissions put the warm bound in the initial parent fence minus one.
    // Reserve child fence 1 for the historical admission that also starts at 1.
    match ctx.lease.originating_fence() {
        1 => 1,
        fence => fence.saturating_sub(1).max(2),
    }
}

#[cfg(test)]
mod admission_context_tests {
    use super::*;

    #[test]
    fn cold_create_admission_rejects_changed_authority_and_target() {
        let mut sandbox = crate::store::agent_access_fixtures::sandbox("create-context");
        sandbox.status = SandboxStatus::Provisioning;
        let admitted_at_ms = 1_000;
        let context = initial_create_context(
            &sandbox,
            MajorOpKind::ProvisionSandbox,
            "fixture-member".into(),
            None,
            admitted_at_ms,
        )
        .unwrap();
        let row = doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "status": "provisioning",
        };
        assert_eq!(context.lease.op_fence, 1);
        assert_eq!(context.lease.deadline_at_ms, admitted_at_ms + 120_000);
        validate_initial_create_context(&sandbox, &context, &row, None, admitted_at_ms).unwrap();

        let mut wrong_operation = context.clone();
        wrong_operation.lease.op_id = "fixture-other-operation".into();
        let mut wrong_deadline = context.clone();
        wrong_deadline.lease.deadline_at_ms += 1;
        let mut wrong_epoch = context.clone();
        wrong_epoch.owner_epoch += 1;
        let mut wrong_generation = context.clone();
        wrong_generation.runtime_generation += 1;
        let mut wrong_target = context;
        wrong_target.quiescence_target = QuiescenceTarget::Allocation {
            allocation_id: "sbx-other-allocation".into(),
            claim: None,
            controller: None,
        };
        for invalid in [
            wrong_operation,
            wrong_deadline,
            wrong_epoch,
            wrong_generation,
            wrong_target,
        ] {
            assert!(matches!(
                validate_initial_create_context(&sandbox, &invalid, &row, None, admitted_at_ms),
                Err(SandboxStoreError::InvalidTransaction(_))
            ));
        }
    }
}
