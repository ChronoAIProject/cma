//! The steps of a Create that belong to the owners of issuing, guards and debts.

use crate::store::outbox_debts::DebtOriginExt as _;
use std::sync::Arc;

use cma_core_store::create_admission::{
    self, CreateAdmissionCalls, CreateCredentialCalls, CreateDebtCalls, CreateStart, HomeDebtForms,
    StoredCredential,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};
use layer2_core::{sandbox_shard_id, CompensationDebtKind};
use layer3_adapter::create_allocation::{AllocationRollbackJournal, CreateAllocation};
use mongodb::bson::{DateTime, Document};
use mongodb::ClientSession;

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::CredentialMaterial;
use crate::store::outbox_debts::{
    DebtResource, DebtWriter, DispatchedHome, GuardRef, HomeReleaseTarget, HomeTarget,
    Op1RollbackAuthority, Op1SuccessAuthority, Origin, PendingIntent, PreparedMintIdentity,
    WriterError,
};
use crate::store::released_runtimes::pin_first_dispatch;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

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
        });
    let start = create_start(warm_receiver_fence, admitted_at.timestamp_millis());
    create_admission::create_context(sandbox, prepared, member, start)
}

fn create_start(warm_receiver_fence: Option<u64>, admitted_at_ms: i64) -> CreateStart {
    CreateStart {
        warm_receiver_fence,
        extra_wait_ms: qualification_wait_ms(),
        admitted_at_ms,
    }
}

/// WPv2 qualification runs (e.g. 8.1-5) arm FP1 before creating sandboxes and hold across
/// a 120s cooldown (+30s slack = 150s), exceeding the 120s production create deadline.
#[cfg(feature = "qualification-hooks")]
fn qualification_wait_ms() -> Option<i64> {
    cma_qualification::warm_pool::global().has_arms().then(|| {
        // A wait beyond every deadline is refused like the overflow it causes.
        i64::try_from(cma_qualification::warm_pool::MAX_HOLD.as_millis()).unwrap_or(i64::MAX)
    })
}

#[cfg(not(feature = "qualification-hooks"))]
fn qualification_wait_ms() -> Option<i64> {
    None
}

/// Admits the parent and mint guard with the owner's existing admission
/// transaction. The caller holds the owner fence and owns the commit.
pub(in crate::store) async fn insert_create_with_guard(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    parent: Document,
    warm_receiver_fence: Option<u64>,
    admitted_at_ms: i64,
) -> Result<Option<GuardRef>, ApplyError> {
    let start = create_start(warm_receiver_fence, admitted_at_ms);
    store
        .core()
        .insert_create(store, tx, (sandbox, ctx), parent, start, admission_calls())
        .await
}

fn admission_calls() -> CreateAdmissionCalls<MongoSandboxStore, GuardRef> {
    CreateAdmissionCalls {
        pin_first_image: |store, parent, sandbox| {
            let mut image = Document::new();
            pin_first_dispatch(store, parent, sandbox, &mut image)?;
            Ok(image)
        },
        hold_credential: |store, tx, sandbox, ctx, admitted_at_ms| {
            Box::pin(async move {
                let guard = create_guard(sandbox, ctx);
                store
                    .outbox_debts()
                    .put_guard(tx, &guard.origin, &guard.mint_key, admitted_at_ms)
                    .await
                    .map_err(debt_error)
            })
        },
    }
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
    create_admission::settle_create_credential(
        (store, custody),
        tx,
        sandbox,
        ctx,
        credential,
        credential_calls(),
    )
    .await
}

fn credential_calls() -> CreateCredentialCalls<
    MongoSandboxStore,
    MongoSandboxCredentialStore,
    CredentialMaterial,
    PreparedMintIdentity,
> {
    CreateCredentialCalls {
        read_supplied: |custody, tx, sandbox| {
            Box::pin(async move {
                custody
                    .get_in_session(sandbox, 1, tx)
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
            })
        },
        observe: |material, sandbox| StoredCredential {
            sandbox_id: &material.sandbox_id,
            owner: material.owner.as_str(),
            source: &material.source,
            authority: &material.authority,
            fits_source: material.matches_source(),
            fits_connection: material.matches_connection(sandbox),
        },
        accepted_issue: |custody, tx, sandbox, ctx, credential| {
            Box::pin(custody.accepted_create_mint_in_session(tx, sandbox, ctx, credential))
        },
        settle_guard: |store, tx, sandbox, ctx, prepared| {
            Box::pin(async move {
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
            })
        },
    }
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
    create_admission::record_create_debts(store, tx, sandbox, ctx, now_ms, debt_calls()).await
}

fn debt_calls() -> CreateDebtCalls<MongoSandboxStore, PendingIntent> {
    CreateDebtCalls {
        home: HomeDebtForms {
            confirmed: |home, receipt, (allocation_id, allocation_uid)| {
                PendingIntent::HomeStorageRelease(Box::new(HomeTarget {
                    allocation_id: allocation_id.to_owned(),
                    allocation_uid: allocation_uid.to_owned(),
                    home: home.request.clone(),
                    receipt: Some(receipt.clone()),
                }))
            },
            dispatched: |home, ctx| {
                let original = DispatchedHome {
                    request: home.request.clone(),
                    operation_id: ctx.lease.op_id.clone(),
                    origin_fence: ctx.lease.originating_fence(),
                    runtime_generation: ctx.runtime_generation,
                };
                let target = HomeReleaseTarget::Dispatched(Box::new(original));
                PendingIntent::HomeReleaseGroup(vec![target])
            },
            reserved: |cleanup| PendingIntent::HomeReservationRelease(Box::new(cleanup)),
        },
        activate_guard: |store, tx, sandbox, ctx, now_ms| {
            Box::pin(async move {
                store
                    .outbox_debts()
                    .activate_guard(
                        tx,
                        &create_guard(sandbox, ctx),
                        &Op1RollbackAuthority,
                        now_ms,
                    )
                    .await
                    .map(|_| ())
                    .map_err(debt_error)
            })
        },
        record_home: |store, tx, sandbox, ctx, home, now_ms| {
            Box::pin(async move {
                store
                    .outbox_debts()
                    .upsert_pending(tx, &create_guard(sandbox, ctx).origin, &[home], now_ms)
                    .await
                    .map(|_| ())
                    .map_err(debt_error)
            })
        },
    }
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

#[cfg(test)]
#[path = "atomic_create/progress_fixtures.rs"]
mod progress_fixtures;
#[cfg(test)]
#[path = "atomic_create"]
mod receiver {
    #[path = "receiver_tests.rs"]
    mod tests;
}
#[path = "atomic_create/terminal_replay.rs"]
mod terminal_replay;

#[cfg(test)]
pub(in crate::store) use progress_fixtures::retirement_slot_release;
