//! Admit a Create, settle its credential and name the debts of its rollback in the caller's transaction.
//!
//! Issuing, guards and debts belong to other owners. They are passed as
//! functions and run in the same session at their original place.

use crate::sandbox_transactions::{conflict, ApplyError};
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use futures_util::future::BoxFuture;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxCredentialSource, SandboxHome, SandboxStoreError,
};
use layer2_core::{sandbox_shard_id, SandboxId};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::HomeVolumeReceipt;
use mongodb::bson::{doc, serialize_to_document, Document};
use mongodb::ClientSession;
use rules::{
    create_credential, create_deadline, create_fence, create_is_admitted, create_kind,
    create_source, home_allocation, home_debt, pins_first_image, reservation_cleanup,
    supplied_credential_is_own, CreateCredential, HomeDebt, ProposedCreate, SuppliedCredential,
};

#[doc(hidden)]
pub mod rules;

const INVALID_CREATE_AUTHORITY: &str = "invalid initial Sandbox create authority";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// When a Create starts, and what it follows.
#[derive(Debug, Clone, Copy)]
pub struct CreateStart {
    /// The fence of the warm receiver that a prepared Create takes over.
    pub warm_receiver_fence: Option<u64>,
    /// How much longer a qualification run may hold a cold Create.
    pub extra_wait_ms: Option<i64>,
    pub admitted_at_ms: i64,
}

/// Build the first operation of a Create on its placed member.
// formal: blocked — Require a placed member, then name the operation and build it. | Layer 2 Sandbox aggregate | Decided by create_admission::rules::create_kind. | create_admission::a_create_needs_a_placed_member
pub fn create_context(
    sandbox: &Sandbox,
    prepared: bool,
    member: Option<String>,
    start: CreateStart,
) -> Result<OperationContext, SandboxStoreError> {
    let member = member.ok_or_else(|| {
        SandboxStoreError::Unavailable("Sandbox create placement is unavailable".into())
    })?;
    initial_create_context(sandbox, create_kind(prepared), member, start)
}

// formal: blocked — Borrow the runtime and its claim, then build the first lease and its target. | Layer 2 Sandbox aggregate | Decided by create_admission::rules::create_source, create_admission::rules::create_deadline and create_admission::rules::create_fence. | create_admission::a_prepared_create_takes_the_claim_of_its_generation
fn initial_create_context(
    sandbox: &Sandbox,
    kind: MajorOpKind,
    member: String,
    start: CreateStart,
) -> Result<OperationContext, SandboxStoreError> {
    let runtime = sandbox
        .runtime
        .as_ref()
        .map(|binding| binding.provision_generation);
    let claim = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.retained_native_claim())
        .map(|claim| (claim, claim.request.runtime_generation));
    let source = create_source(kind, runtime, claim).ok_or(SandboxStoreError::Conflict)?;
    let mut lease = ActiveOpLease::successor(
        None,
        format!("create:{}", sandbox.id),
        kind,
        member,
        start.admitted_at_ms,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    lease.deadline_at_ms = create_deadline(kind, lease.deadline_at_ms, start.extra_wait_ms)
        .ok_or(SandboxStoreError::Conflict)?;
    lease.op_fence = create_fence(kind, lease.op_fence, start.warm_receiver_fence)
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: source.generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str()),
            claim: source.claim.map(|claim| ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            }),
            controller: None,
        },
    })
}

/// Admit only the operation that this Create builds itself, on its own row.
// formal: blocked — Build the expected operation again and borrow the named fields of the row. | BSON and Layer 2 Sandbox aggregate | Decided by create_admission::rules::create_is_admitted. | create_admission::a_create_is_admitted_only_with_its_own_operation_and_row
pub fn admit_create(
    sandbox: &Sandbox,
    ctx: &OperationContext,
    parent: &Document,
    start: CreateStart,
) -> Result<(), SandboxStoreError> {
    let lease = &ctx.lease;
    let expected =
        initial_create_context(sandbox, lease.op_kind, lease.owner_member.clone(), start)
            .map_err(|_| invalid())?;
    let create = ProposedCreate {
        sandbox_id: sandbox.id.as_str(),
        owner: sandbox.owner.as_str(),
        status: sandbox.status,
        row_id: parent.get_str("_id").ok(),
        row_owner: parent.get_str("owner").ok(),
        row_status: parent.get_str("status").ok(),
        operation: ctx,
    };
    if !create_is_admitted(&create, &expected, |proposed, expected| {
        proposed == expected
    }) {
        return Err(invalid());
    }
    Ok(())
}

/// The operation fields of an admitted Create row.
// formal: blocked — Encode the operation. A value that has no stored form is refused. | BSON | No choice here. | create_admission::an_admitted_create_stores_its_whole_operation
pub fn create_operation_fields(ctx: &OperationContext) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "op_lease": serialize_to_document(&ctx.lease).map_err(|_| invalid())?,
        "shard_id": i32::from(sandbox_shard_id(ctx.sandbox_id.as_str())),
        "owner_epoch": i64::try_from(ctx.owner_epoch).map_err(|_| invalid())?,
        "runtime_generation": i64::try_from(ctx.runtime_generation).map_err(|_| invalid())?,
        "op_quiescence_target": serialize_to_document(&ctx.quiescence_target)
            .map_err(|_| invalid())?,
    })
}

/// What other owners do for an admitted Create.
pub struct CreateAdmissionCalls<S, G> {
    /// The fields that pin the image of a first start.
    pub pin_first_image: fn(&S, &Document, &Sandbox) -> Result<Document, SandboxStoreError>,
    /// Hold the credential that the Create will issue.
    pub hold_credential: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a Sandbox,
        &'a OperationContext,
        i64,
    ) -> Step<'a, G>,
}

impl CoreStore {
    /// Admit the parent and its credential guard with the owner's existing
    /// transaction. The caller holds the owner fence and owns the commit.
    // formal: blocked — Admit the operation, insert the row with it, then hold a credential that is issued later. | MongoDB driver | Decided by create_admission::rules::pins_first_image and create_admission::rules::create_credential. | create_admission::a_refused_create_writes_nothing
    pub async fn insert_create<S, G>(
        &self,
        store: &S,
        session: &mut ClientSession,
        (sandbox, ctx): (&Sandbox, &OperationContext),
        mut parent: Document,
        start: CreateStart,
        calls: CreateAdmissionCalls<S, G>,
    ) -> Result<Option<G>, ApplyError> {
        admit_create(sandbox, ctx, &parent, start).map_err(ApplyError::Domain)?;
        if pins_first_image(ctx.lease.op_kind) {
            let image =
                (calls.pin_first_image)(store, &parent, sandbox).map_err(ApplyError::Domain)?;
            parent.extend(image);
        }
        parent.extend(create_operation_fields(ctx).map_err(ApplyError::Domain)?);
        self.sandboxes()
            .insert_one(parent)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        match create_credential(sandbox.credential.source.is_managed()) {
            CreateCredential::Guarded => {
                (calls.hold_credential)(store, session, sandbox, ctx, start.admitted_at_ms)
                    .await
                    .map(Some)
            }
            CreateCredential::Supplied => Ok(None),
        }
    }
}

/// The stored credential that a Create without an issue uses.
pub struct StoredCredential<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a str,
    pub source: &'a SandboxCredentialSource,
    pub authority: &'a SandboxCredentialAuthority,
    /// The secret is the one that the source names.
    pub fits_source: bool,
    /// The route is the one that the selected connection names.
    pub fits_connection: bool,
}

/// What the credential owners do when a Create is published.
pub struct CreateCredentialCalls<S, C, M, I> {
    pub read_supplied: for<'a> fn(
        &'a C,
        &'a mut ClientSession,
        &'a SandboxId,
    ) -> BoxFuture<'a, Result<Option<M>, SandboxStoreError>>,
    pub observe: for<'a> fn(&'a M, &'a Sandbox) -> StoredCredential<'a>,
    /// Read the issue that the provider accepted for exactly this Create.
    pub accepted_issue: for<'a> fn(
        &'a C,
        &'a mut ClientSession,
        &'a Sandbox,
        &'a OperationContext,
        &'a SandboxCredentialAuthority,
    ) -> Step<'a, I>,
    /// Discharge the guard with that issue.
    pub settle_guard: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a Sandbox,
        &'a OperationContext,
        I,
    ) -> Step<'a, ()>,
}

/// Discharge the same prepared issue after the exact guarded Active write.
// formal: blocked — Read the supplied credential and check it, or read the accepted issue and discharge its guard. | MongoDB driver | Decided by create_admission::rules::create_credential. | create_admission::a_managed_credential_is_accepted_before_its_guard_is_settled
pub async fn settle_create_credential<S, C, M, I>(
    (store, custody): (&S, &C),
    session: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    credential: &SandboxCredentialAuthority,
    calls: CreateCredentialCalls<S, C, M, I>,
) -> Result<(), ApplyError> {
    match create_credential(sandbox.credential.source.is_managed()) {
        CreateCredential::Supplied => {
            let stored = (calls.read_supplied)(custody, session, &sandbox.id)
                .await
                .map_err(ApplyError::Domain)?
                .ok_or_else(conflict)?;
            require_supplied_credential(&(calls.observe)(&stored, sandbox), sandbox, credential)
        }
        CreateCredential::Guarded => {
            let issue = (calls.accepted_issue)(custody, session, sandbox, ctx, credential).await?;
            (calls.settle_guard)(store, session, sandbox, ctx, issue).await
        }
    }
}

/// Require the exact supplied credential that the Create names.
// formal: blocked — Borrow the four compared values of both credentials. | Layer 2 Sandbox aggregate | Decided by create_admission::rules::supplied_credential_is_own. | create_admission::only_the_named_supplied_credential_is_used
pub fn require_supplied_credential(
    stored: &StoredCredential<'_>,
    sandbox: &Sandbox,
    credential: &SandboxCredentialAuthority,
) -> Result<(), ApplyError> {
    if !supplied_credential_is_own(
        &SuppliedCredential {
            sandbox_id: stored.sandbox_id.as_str(),
            owner: stored.owner,
            source: stored.source,
            authority: stored.authority,
        },
        &SuppliedCredential {
            sandbox_id: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            source: &sandbox.credential.source,
            authority: credential,
        },
        |stored, named| stored == named,
        |stored, named| stored == named,
        stored.fits_source,
        stored.fits_connection,
    ) {
        return Err(conflict());
    }
    Ok(())
}

/// The recorded forms of a Home debt.
pub struct HomeDebtForms<D> {
    /// Release the confirmed Home by its allocation and the identity of that allocation.
    pub confirmed: fn(&SandboxHome, &HomeVolumeReceipt, (&str, &str)) -> D,
    /// Release what the original request may have made.
    pub dispatched: fn(&SandboxHome, &OperationContext) -> D,
    pub reserved: fn(NativePoolCleanup) -> D,
}

/// What the debt owner does when a Create is rolled back.
pub struct CreateDebtCalls<S, D> {
    pub home: HomeDebtForms<D>,
    /// Revoke what was issued under the guard.
    pub activate_guard: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a Sandbox,
        &'a OperationContext,
        i64,
    ) -> Step<'a, ()>,
    pub record_home: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a Sandbox,
        &'a OperationContext,
        D,
        i64,
    ) -> Step<'a, ()>,
}

/// Publish debts after the guarded Failed write and before the transaction
/// that settled startup commands and released the owner slot commits.
// formal: blocked — Name the Home debt before any write, then activate the guard and record that debt. | MongoDB driver | Decided by create_admission::rules::create_credential. | create_admission::a_rollback_names_its_home_debt_before_any_write
pub async fn record_create_debts<S, D>(
    store: &S,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    ctx: &OperationContext,
    now_ms: i64,
    calls: CreateDebtCalls<S, D>,
) -> Result<(), ApplyError> {
    let home = sandbox
        .lifecycle
        .home
        .as_deref()
        .map(|home| rollback_home_debt(home, ctx, &calls.home))
        .transpose()
        .map_err(ApplyError::Domain)?
        .flatten();
    match create_credential(sandbox.credential.source.is_managed()) {
        CreateCredential::Guarded => {
            (calls.activate_guard)(store, session, sandbox, ctx, now_ms).await?
        }
        CreateCredential::Supplied => {}
    }
    match home {
        Some(home) => (calls.record_home)(store, session, sandbox, ctx, home, now_ms).await,
        None => Ok(()),
    }
}

/// Name exactly what a rolled back Create must release for its Home.
// formal: blocked — Borrow the evidence of the Home and build the chosen form. | Layer 2 Sandbox aggregate | Decided by create_admission::rules::home_debt and create_admission::rules::reservation_cleanup. | create_admission::a_rollback_releases_exactly_the_home_it_can_name
pub fn rollback_home_debt<D>(
    home: &SandboxHome,
    ctx: &OperationContext,
    forms: &HomeDebtForms<D>,
) -> Result<Option<D>, SandboxStoreError> {
    match home_debt(
        home.released,
        home.receipt.as_ref(),
        home.native_pool.as_ref(),
        ctx.lease.op_kind,
    ) {
        HomeDebt::None => Ok(None),
        HomeDebt::Confirmed(receipt) => Ok(Some((forms.confirmed)(
            home,
            receipt,
            confirmed_allocation(receipt)?,
        ))),
        HomeDebt::Dispatched => Ok(Some((forms.dispatched)(home, ctx))),
        HomeDebt::Reservation(native) => Ok(Some((forms.reserved)(reservation_cleanup(
            native.cleanup.clone(),
            || NativePoolCleanup {
                request: native.request.clone(),
                claim: native.claim.clone(),
                members: Vec::new(),
            },
        )))),
        HomeDebt::Unnamed => Err(SandboxStoreError::Corrupt(
            "create rollback home lacks its allocation authority".into(),
        )),
    }
}

// formal: blocked — Borrow the claimed member or the storage of a confirmed Home. | Layer 3 receipt | Decided by create_admission::rules::home_allocation. | create_admission::a_confirmed_home_is_released_by_its_own_allocation
fn confirmed_allocation(receipt: &HomeVolumeReceipt) -> Result<(&str, &str), SandboxStoreError> {
    let native = receipt.native_authority.as_ref().map(|native| {
        (
            native.claim.sandbox_name.as_deref(),
            native.sandbox_uid.as_str(),
        )
    });
    home_allocation(
        native,
        (
            receipt.storage_reference.as_str(),
            receipt.storage_generation.as_str(),
        ),
    )
    .ok_or_else(|| {
        SandboxStoreError::Corrupt("create rollback native home lacks its member identity".into())
    })
}

// formal: no decision — Name the refusal of a Create that is not its own.
fn invalid() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(INVALID_CREATE_AUTHORITY)
}
