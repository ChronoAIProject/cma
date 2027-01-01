use super::retained_provider_readback::{retained_native_home_at, retained_source};
use super::retained_revive_readback::unreachable_session;
use cma_core_store::create_admission::rules::{
    create_credential, create_deadline, create_fence, create_is_admitted, create_kind,
    create_source, home_allocation, home_debt, pins_first_image, reservation_cleanup,
    supplied_credential_is_own, CreateCredential, CreateSource, HomeDebt, ProposedCreate,
    SuppliedCredential,
};
use cma_core_store::create_admission::{
    admit_create, create_context, create_operation_fields, record_create_debts,
    require_supplied_credential, rollback_home_debt, settle_create_credential,
    CreateAdmissionCalls, CreateCredentialCalls, CreateDebtCalls, CreateStart, HomeDebtForms,
    StoredCredential,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceTarget};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxCredentialSource, SandboxStatus, SandboxStoreError,
};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::HomeVolumeReceipt;
use mongodb::bson::{doc, serialize_to_document, Document};
use std::sync::{LazyLock, Mutex};

use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox, ReviveSandbox};

const START: CreateStart = CreateStart {
    warm_receiver_fence: None,
    extra_wait_ms: None,
    admitted_at_ms: 1_000,
};

fn conflicts<T>(result: &Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

fn is_invalid<T>(result: &Result<T, SandboxStoreError>) -> bool {
    matches!(
        result,
        Err(SandboxStoreError::InvalidTransaction(
            "invalid initial Sandbox create authority"
        ))
    )
}

/// A provisioning Sandbox that holds the claim of its generation 7.
fn prepared() -> Sandbox {
    // Each reserved Home is a new one, so every row of a test shares this source.
    static SOURCE: LazyLock<Sandbox> = LazyLock::new(|| {
        let mut sandbox = retained_source();
        let home = retained_native_home_at(sandbox.id.as_str(), 7);
        sandbox.status = SandboxStatus::Provisioning;
        sandbox.lifecycle.home_recovery = None;
        sandbox.lifecycle.home = Some(Box::new(home));
        sandbox
    });
    SOURCE.clone()
}

fn cold() -> Sandbox {
    let mut sandbox = prepared();
    sandbox.runtime = None;
    sandbox.lifecycle = Default::default();
    sandbox
}

fn context(sandbox: &Sandbox, prepared: bool, start: CreateStart) -> OperationContext {
    create_context(sandbox, prepared, Some("member".into()), start).unwrap()
}

/// The first operation of a Create without a prepared Machine.
pub(super) fn started(sandbox: &Sandbox) -> OperationContext {
    context(sandbox, false, START)
}

fn row(sandbox: &Sandbox) -> Document {
    doc! {
        "_id": sandbox.id.as_str(),
        "owner": sandbox.owner.as_str(),
        "status": "provisioning",
    }
}

fn authority(generation: u64) -> SandboxCredentialAuthority {
    SandboxCredentialAuthority {
        generation,
        provider_key_id: "key".into(),
        provider_state_version: 1,
        issued_at: "2026-12-31T00:00:00Z".into(),
        expires_at: "2027-01-31T00:00:00Z".into(),
        grant_fingerprint: "grant".into(),
    }
}

fn supplied_source(digit: &str) -> SandboxCredentialSource {
    SandboxCredentialSource::Provided {
        key_sha256: digit.repeat(64),
    }
}

#[test]
fn each_create_names_its_operation() {
    assert_eq!(create_kind(true), ClaimPreparedSandbox);
    assert_eq!(create_kind(false), ProvisionSandbox);
}

#[test]
fn a_create_needs_a_placed_member() {
    for prepared_create in [false, true] {
        // The place is asked before the Sandbox, so a cold Sandbox gets the same answer.
        let unplaced = create_context(&cold(), prepared_create, None, START);
        assert!(matches!(
            unplaced,
            Err(SandboxStoreError::Unavailable(text))
                if text == "Sandbox create placement is unavailable"
        ));
    }
    let placed = context(&cold(), false, START);
    assert_eq!(placed.lease.owner_member, "member");
    assert_eq!(placed.lease.op_kind, ProvisionSandbox);
}

#[test]
fn a_prepared_create_takes_the_claim_of_its_generation() {
    let own = Some(CreateSource {
        generation: 3,
        claim: Some("claim"),
    });
    let claim = |generation| Some(("claim", generation));
    let bound = Some(Some(3));
    assert_eq!(create_source(ClaimPreparedSandbox, bound, claim(3)), own);
    for (runtime, claim) in [
        (bound, claim(2)),
        (bound, None),
        (Some(Some(0)), claim(0)),
        (Some(None), claim(3)),
        (None, claim(3)),
    ] {
        assert_eq!(create_source(ClaimPreparedSandbox, runtime, claim), None);
    }
    let first = Some(CreateSource {
        generation: 1,
        claim: None,
    });
    assert_eq!(create_source(ProvisionSandbox, None, claim(3)), first);
    assert_eq!(create_source(ProvisionSandbox, bound, claim(3)), None);
    assert_eq!(create_source(ReviveSandbox, None, claim(3)), None);

    // The driver reads the same evidence from the Sandbox.
    let sandbox = prepared();
    let taken = context(&sandbox, true, START);
    assert_eq!(taken.runtime_generation, 7);
    let QuiescenceTarget::Allocation {
        allocation_id,
        claim: Some(version),
        controller: None,
    } = &taken.quiescence_target
    else {
        panic!("a prepared Create watches its claim");
    };
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let held = home.retained_native_claim().unwrap();
    assert_eq!(allocation_id, &format!("sbx-{}", sandbox.id));
    assert_eq!(version.uid, held.uid);
    assert_eq!(version.resource_version, held.resource_version);
    let member = || Some("member".to_owned());
    let mut older = sandbox.clone();
    older.runtime.as_mut().unwrap().provision_generation = Some(6);
    let mut released = sandbox.clone();
    released.lifecycle.home.as_mut().unwrap().released = true;
    for refused in [older, released, cold()] {
        assert!(conflicts(&create_context(&refused, true, member(), START)));
    }
    assert!(conflicts(&create_context(&sandbox, false, member(), START)));
}

#[test]
fn a_prepared_create_follows_its_warm_receiver() {
    const LAST: u64 = i64::MAX as u64 - 2;
    assert_eq!(create_fence(ProvisionSandbox, 1, None), Some(1));
    assert_eq!(create_fence(ClaimPreparedSandbox, 1, None), Some(1));
    assert_eq!(create_fence(ClaimPreparedSandbox, 1, Some(7)), Some(8));
    assert_eq!(
        create_fence(ClaimPreparedSandbox, 1, Some(LAST)),
        Some(LAST + 1)
    );
    for warm in [0, LAST + 1, LAST + 2, u64::MAX] {
        assert_eq!(create_fence(ClaimPreparedSandbox, 1, Some(warm)), None);
    }
    assert_eq!(create_fence(ProvisionSandbox, 1, Some(7)), None);

    let warm = |fence| CreateStart {
        warm_receiver_fence: Some(fence),
        ..START
    };
    assert_eq!(context(&prepared(), true, warm(7)).lease.op_fence, 8);
    let member = || Some("member".to_owned());
    let zero = create_context(&prepared(), true, member(), warm(0));
    let cold = create_context(&cold(), false, member(), warm(7));
    assert!(conflicts(&zero) && conflicts(&cold));
}

#[test]
fn only_a_held_cold_create_waits_longer() {
    assert_eq!(create_deadline(ProvisionSandbox, 1_000, None), Some(1_000));
    assert_eq!(
        create_deadline(ProvisionSandbox, 1_000, Some(500)),
        Some(1_500)
    );
    assert_eq!(
        create_deadline(ClaimPreparedSandbox, 1_000, Some(500)),
        Some(1_000)
    );
    assert_eq!(create_deadline(ProvisionSandbox, 1, Some(i64::MAX)), None);

    let held = CreateStart {
        extra_wait_ms: Some(500),
        ..START
    };
    let (cold, prepared) = (cold(), prepared());
    let deadline = |sandbox, prepared, start| {
        let ctx: OperationContext = context(sandbox, prepared, start);
        ctx.lease.deadline_at_ms
    };
    assert_eq!(deadline(&cold, false, START), 121_000);
    assert_eq!(deadline(&cold, false, held), 121_500);
    // A prepared Create has its own limit of 30 seconds and never waits longer.
    assert_eq!(deadline(&prepared, true, held), 31_000);
}

#[test]
fn a_create_is_admitted_only_with_its_own_operation_and_row() {
    let same = |left: &u8, right: &u8| left == right;
    let own = || ProposedCreate {
        sandbox_id: "sandbox",
        owner: "owner",
        status: SandboxStatus::Provisioning,
        row_id: Some("sandbox"),
        row_owner: Some("owner"),
        row_status: Some("provisioning"),
        operation: &1,
    };
    assert!(create_is_admitted(&own(), &1, same));
    assert!(!create_is_admitted(&own(), &2, same));
    for refused in [
        ProposedCreate {
            status: SandboxStatus::Failed,
            ..own()
        },
        ProposedCreate {
            row_id: Some("other"),
            ..own()
        },
        ProposedCreate {
            row_owner: Some("other"),
            ..own()
        },
        ProposedCreate {
            row_status: Some("failed"),
            ..own()
        },
        ProposedCreate {
            row_id: None,
            ..own()
        },
    ] {
        assert!(!create_is_admitted(&refused, &1, same));
    }

    let sandbox = prepared();
    let ctx = context(&sandbox, true, START);
    admit_create(&sandbox, &ctx, &row(&sandbox), START).unwrap();
    for field in ["_id", "owner", "status"] {
        let mut changed = row(&sandbox);
        changed.insert(field, "other");
        assert!(is_invalid(&admit_create(&sandbox, &ctx, &changed, START)));
        changed.insert(field, 1);
        assert!(is_invalid(&admit_create(&sandbox, &ctx, &changed, START)));
    }
    let later = CreateStart {
        admitted_at_ms: 1_001,
        ..START
    };
    let moved = admit_create(&sandbox, &ctx, &row(&sandbox), later);
    // A Sandbox that cannot start this Create is refused with the same answer.
    let cold = cold();
    let foreign = admit_create(&cold, &ctx, &row(&cold), START);
    assert!(is_invalid(&moved) && is_invalid(&foreign));
}

#[test]
fn cold_create_admission_rejects_changed_authority_and_target() {
    let sandbox = cold();
    let context = context(&sandbox, false, START);
    let row = row(&sandbox);
    assert_eq!(context.lease.op_fence, 1);
    assert_eq!(context.lease.deadline_at_ms, START.admitted_at_ms + 120_000);
    admit_create(&sandbox, &context, &row, START).unwrap();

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
        assert!(is_invalid(&admit_create(&sandbox, &invalid, &row, START)));
    }
}

#[test]
fn an_admitted_create_stores_its_whole_operation() {
    let ctx = context(&prepared(), true, START);
    let shard = i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str()));
    assert_eq!(
        create_operation_fields(&ctx).unwrap(),
        doc! {
            "op_lease": serialize_to_document(&ctx.lease).unwrap(),
            "shard_id": shard,
            "owner_epoch": 1_i64,
            "runtime_generation": 7_i64,
            "op_quiescence_target": serialize_to_document(&ctx.quiescence_target).unwrap(),
        }
    );
    let mut far_epoch = ctx.clone();
    far_epoch.owner_epoch = u64::MAX;
    let mut far_generation = ctx;
    far_generation.runtime_generation = u64::MAX;
    for far in [far_epoch, far_generation] {
        assert!(is_invalid(&create_operation_fields(&far)));
    }
}

#[test]
fn only_a_cold_create_pins_its_first_image() {
    assert!(pins_first_image(ProvisionSandbox));
    assert!(!pins_first_image(ClaimPreparedSandbox));
}

#[tokio::test]
async fn a_refused_create_writes_nothing() {
    let (_database, store, mut session) = unreachable_session().await;
    let calls = || CreateAdmissionCalls::<Mutex<u8>, ()> {
        pin_first_image: |pinned, _, _| {
            *pinned.lock().unwrap() += 1;
            Ok(Document::new())
        },
        hold_credential: |_, _, _, _, _| panic!("no row was written"),
    };
    let pinned = Mutex::new(0);
    let sandbox = cold();
    let ctx = context(&sandbox, false, START);
    let mut foreign = ctx.clone();
    foreign.owner_epoch = 2;
    let refused = store
        .insert_create(
            &pinned,
            &mut session,
            (&sandbox, &foreign),
            row(&sandbox),
            START,
            calls(),
        )
        .await;
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(_)))
    ));
    assert_eq!(*pinned.lock().unwrap(), 0);
    // A failed insert ends the admission before the credential is held.
    let unwritten = store
        .insert_create(
            &pinned,
            &mut session,
            (&sandbox, &ctx),
            row(&sandbox),
            START,
            calls(),
        )
        .await;
    assert!(matches!(unwritten, Err(ApplyError::Driver(_))));
    assert_eq!(*pinned.lock().unwrap(), 1);
    // A prepared Create keeps the image that already runs.
    let warm = prepared();
    let unwritten = store
        .insert_create(
            &pinned,
            &mut session,
            (&warm, &context(&warm, true, START)),
            row(&warm),
            START,
            calls(),
        )
        .await;
    assert!(matches!(unwritten, Err(ApplyError::Driver(_))));
    assert_eq!(*pinned.lock().unwrap(), 1);
    // An image that cannot be pinned stops the Create before its row.
    let unpinned = CreateAdmissionCalls {
        pin_first_image: |_, _, _| Err(SandboxStoreError::Corrupt("image".into())),
        ..calls()
    };
    let refused = store
        .insert_create(
            &pinned,
            &mut session,
            (&sandbox, &ctx),
            row(&sandbox),
            START,
            unpinned,
        )
        .await;
    assert!(matches!(
        refused,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) if text == "image"
    ));
}

#[test]
fn a_managed_credential_is_guarded() {
    assert_eq!(create_credential(true), CreateCredential::Guarded);
    assert_eq!(create_credential(false), CreateCredential::Supplied);
}

#[test]
fn only_the_named_supplied_credential_is_used() {
    let same = |left: &u8, right: &u8| left == right;
    let credential = |sandbox_id, owner, source, authority| SuppliedCredential {
        sandbox_id,
        owner,
        source,
        authority,
    };
    let own = credential("sandbox", "owner", &1, &1);
    let accepts = |stored: SuppliedCredential<'_, u8, u8>, source, connection| {
        supplied_credential_is_own(&stored, &own, same, same, source, connection)
    };
    let named = || credential("sandbox", "owner", &1, &1);
    assert!(accepts(named(), true, true));
    assert!(!accepts(named(), false, true));
    assert!(!accepts(named(), true, false));
    assert!(!accepts(credential("other", "owner", &1, &1), true, true));
    assert!(!accepts(credential("sandbox", "other", &1, &1), true, true));
    assert!(!accepts(credential("sandbox", "owner", &2, &1), true, true));
    assert!(!accepts(credential("sandbox", "owner", &1, &2), true, true));

    let mut sandbox = cold();
    sandbox.credential.source = supplied_source("c");
    let (named, other) = (authority(1), authority(2));
    let other_source = supplied_source("d");
    let other_id = layer2_core::SandboxId("sbx-other".into());
    let stored = || StoredCredential {
        sandbox_id: &sandbox.id,
        owner: sandbox.owner.as_str(),
        source: &sandbox.credential.source,
        authority: &named,
        fits_source: true,
        fits_connection: true,
    };
    assert!(require_supplied_credential(&stored(), &sandbox, &named).is_ok());
    for refused in [
        StoredCredential {
            sandbox_id: &other_id,
            ..stored()
        },
        StoredCredential {
            owner: "other",
            ..stored()
        },
        StoredCredential {
            source: &other_source,
            ..stored()
        },
        StoredCredential {
            authority: &other,
            ..stored()
        },
        StoredCredential {
            fits_source: false,
            ..stored()
        },
        StoredCredential {
            fits_connection: false,
            ..stored()
        },
    ] {
        assert!(matches!(
            require_supplied_credential(&refused, &sandbox, &named),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
}

/// The steps that a test store was asked for, in their order.
type Steps = Mutex<Vec<&'static str>>;

fn took(steps: &Steps, step: &'static str) {
    steps.lock().unwrap().push(step);
}

fn taken(steps: &Steps) -> Vec<&'static str> {
    std::mem::take(&mut *steps.lock().unwrap())
}

#[tokio::test]
async fn a_managed_credential_is_accepted_before_its_guard_is_settled() {
    let (_database, _store, mut session) = unreachable_session().await;
    let calls = || CreateCredentialCalls::<Steps, Steps, SandboxCredentialAuthority, &str> {
        read_supplied: |steps, _, _| {
            took(steps, "read");
            Box::pin(async { Ok(Some(authority(1))) })
        },
        observe: |stored, sandbox| StoredCredential {
            sandbox_id: &sandbox.id,
            owner: sandbox.owner.as_str(),
            source: &sandbox.credential.source,
            authority: stored,
            fits_source: true,
            fits_connection: true,
        },
        accepted_issue: |steps, _, _, _, _| {
            took(steps, "accept");
            Box::pin(async { Ok("issue") })
        },
        settle_guard: |steps, _, _, _, issue| {
            assert_eq!(issue, "issue");
            took(steps, "settle");
            Box::pin(async { Ok(()) })
        },
    };
    let steps = Steps::default();
    let managed = cold();
    assert!(managed.credential.source.is_managed());
    let ctx = context(&managed, false, START);
    let mut supplied = managed.clone();
    supplied.credential.source = supplied_source("c");
    let named = authority(1);
    let both = (&steps, &steps);

    let settled = settle_create_credential(both, &mut session, &managed, &ctx, &named, calls());
    assert!(settled.await.is_ok());
    assert_eq!(taken(&steps), ["accept", "settle"]);
    // An issue that was not accepted settles no guard.
    let refusing = CreateCredentialCalls {
        accepted_issue: |steps, _, _, _, _| {
            took(steps, "accept");
            Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::Conflict)) })
        },
        ..calls()
    };
    let refused = settle_create_credential(both, &mut session, &managed, &ctx, &named, refusing);
    assert!(matches!(
        refused.await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    assert_eq!(taken(&steps), ["accept"]);
    // A supplied credential is read and has no guard.
    let used = settle_create_credential(both, &mut session, &supplied, &ctx, &named, calls());
    assert!(used.await.is_ok());
    assert_eq!(taken(&steps), ["read"]);
    let other = authority(2);
    let missing = CreateCredentialCalls {
        read_supplied: |_, _, _| Box::pin(async { Ok(None) }),
        ..calls()
    };
    for (calls, named) in [(calls(), &other), (missing, &named)] {
        let refused = settle_create_credential(both, &mut session, &supplied, &ctx, named, calls);
        assert!(matches!(
            refused.await,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
    let unread = CreateCredentialCalls {
        read_supplied: |_, _, _| {
            Box::pin(async { Err(SandboxStoreError::Unavailable("custody".into())) })
        },
        ..calls()
    };
    let refused = settle_create_credential(both, &mut session, &supplied, &ctx, &named, unread);
    assert!(matches!(
        refused.await,
        Err(ApplyError::Domain(SandboxStoreError::Unavailable(text))) if text == "custody"
    ));
}

/// The form that a rollback records for its Home.
#[derive(Debug, PartialEq, Eq)]
enum Recorded {
    Confirmed(HomeVolumeReceipt, String, String),
    Dispatched(String, String),
    Reserved(NativePoolCleanup),
}

const FORMS: HomeDebtForms<Recorded> = HomeDebtForms {
    confirmed: |_, receipt, (id, identity)| {
        Recorded::Confirmed(receipt.clone(), id.into(), identity.into())
    },
    dispatched: |home, ctx| {
        Recorded::Dispatched(home.request.volume_id.clone(), ctx.lease.op_id.clone())
    },
    reserved: Recorded::Reserved,
};

#[test]
fn a_rollback_releases_exactly_the_home_it_can_name() {
    let (receipt, native) = (Some("receipt"), Some("native"));
    assert_eq!(
        home_debt(true, receipt, native, ProvisionSandbox),
        HomeDebt::None
    );
    assert_eq!(
        home_debt(false, receipt, native, ClaimPreparedSandbox),
        HomeDebt::Confirmed("receipt")
    );
    assert_eq!(
        home_debt(false, None::<&str>, native, ProvisionSandbox),
        HomeDebt::Reservation("native")
    );
    assert_eq!(
        home_debt(false, None::<&str>, None::<&str>, ProvisionSandbox),
        HomeDebt::Dispatched
    );
    assert_eq!(
        home_debt(false, None::<&str>, None::<&str>, ClaimPreparedSandbox),
        HomeDebt::Unnamed
    );

    let warm = prepared();
    let claim = context(&warm, true, START);
    let provision = context(&cold(), false, START);
    let home = warm.lifecycle.home.as_deref().unwrap();
    let mut released = home.clone();
    released.released = true;
    assert_eq!(rollback_home_debt(&released, &claim, &FORMS).unwrap(), None);
    // A pool Home without a receipt gives back what its claim reserved.
    let mut reserved = home.clone();
    reserved.receipt = None;
    let pool = reserved.native_pool.as_ref().unwrap();
    let fresh = NativePoolCleanup {
        request: pool.request.clone(),
        claim: pool.claim.clone(),
        members: Vec::new(),
    };
    assert_eq!(
        rollback_home_debt(&reserved, &claim, &FORMS).unwrap(),
        Some(Recorded::Reserved(fresh))
    );
    // A cold Home that was never answered is released by its request.
    let mut sent = reserved;
    sent.native_pool = None;
    assert_eq!(
        rollback_home_debt(&sent, &provision, &FORMS).unwrap(),
        Some(Recorded::Dispatched(
            sent.request.volume_id.clone(),
            provision.lease.op_id.clone()
        ))
    );
    assert!(matches!(
        rollback_home_debt(&sent, &claim, &FORMS),
        Err(SandboxStoreError::Corrupt(text))
            if text == "create rollback home lacks its allocation authority"
    ));
}

#[test]
fn a_confirmed_home_is_released_by_its_own_allocation() {
    let storage = ("storage", "generation");
    assert_eq!(
        home_allocation(Some((Some("member"), "sandbox")), storage),
        Some(("member", "sandbox"))
    );
    assert_eq!(home_allocation(Some((None, "sandbox")), storage), None);
    assert_eq!(home_allocation(None, storage), Some(storage));

    let warm = prepared();
    let ctx = context(&warm, true, START);
    let home = warm.lifecycle.home.as_deref().unwrap();
    let receipt = home.receipt.clone().unwrap();
    let native = receipt.native_authority.clone().unwrap();
    assert_eq!(
        rollback_home_debt(home, &ctx, &FORMS).unwrap(),
        Some(Recorded::Confirmed(
            receipt.clone(),
            native.claim.sandbox_name.clone().unwrap(),
            native.sandbox_uid.clone()
        ))
    );
    let mut nameless = home.clone();
    let authority = &mut nameless.receipt.as_mut().unwrap().native_authority;
    authority.as_mut().unwrap().claim.sandbox_name = None;
    assert!(matches!(
        rollback_home_debt(&nameless, &ctx, &FORMS),
        Err(SandboxStoreError::Corrupt(text))
            if text == "create rollback native home lacks its member identity"
    ));
    let mut stored = home.clone();
    stored.receipt.as_mut().unwrap().native_authority = None;
    let receipt = stored.receipt.clone().unwrap();
    let (id, identity) = (
        receipt.storage_reference.clone(),
        receipt.storage_generation.clone(),
    );
    assert_eq!(
        rollback_home_debt(&stored, &ctx, &FORMS).unwrap(),
        Some(Recorded::Confirmed(receipt, id, identity))
    );
}

#[test]
fn a_recorded_cleanup_keeps_its_members() {
    assert_eq!(
        reservation_cleanup(Some("recorded"), || panic!("a cleanup was recorded")),
        "recorded"
    );
    assert_eq!(reservation_cleanup(None, || "new"), "new");

    let warm = prepared();
    let ctx = context(&warm, true, START);
    let mut home = warm.lifecycle.home.as_deref().unwrap().clone();
    home.receipt = None;
    let pool = home.native_pool.as_mut().unwrap();
    // The recorded cleanup names no claim, unlike the pool record.
    let recorded = NativePoolCleanup {
        request: pool.request.clone(),
        claim: None,
        members: Vec::new(),
    };
    assert!(pool.claim.is_some());
    pool.cleanup = Some(recorded.clone());
    assert_eq!(
        rollback_home_debt(&home, &ctx, &FORMS).unwrap(),
        Some(Recorded::Reserved(recorded))
    );
}

#[tokio::test]
async fn a_rollback_names_its_home_debt_before_any_write() {
    let (_database, _store, mut session) = unreachable_session().await;
    let calls = || CreateDebtCalls::<Steps, Recorded> {
        home: FORMS,
        activate_guard: |steps, _, _, _, now_ms| {
            assert_eq!(now_ms, 5);
            took(steps, "guard");
            Box::pin(async { Ok(()) })
        },
        record_home: |steps, _, _, _, home, now_ms| {
            assert_eq!(now_ms, 5);
            assert!(matches!(home, Recorded::Confirmed(..)));
            took(steps, "home");
            Box::pin(async { Ok(()) })
        },
    };
    let steps = Steps::default();
    let managed = prepared();
    let ctx = context(&managed, true, START);
    let mut supplied = managed.clone();
    supplied.credential.source = supplied_source("c");
    let mut homeless = managed.clone();
    homeless.lifecycle.home = None;
    for (sandbox, expected) in [
        (&managed, vec!["guard", "home"]),
        (&supplied, vec!["home"]),
        (&homeless, vec!["guard"]),
    ] {
        let recorded = record_create_debts(&steps, &mut session, sandbox, &ctx, 5, calls());
        assert!(recorded.await.is_ok());
        assert_eq!(taken(&steps), expected);
    }
    // A Home that names nothing stops the rollback before its guard is touched.
    let mut damaged = managed.clone();
    let home = damaged.lifecycle.home.as_mut().unwrap();
    home.receipt = None;
    home.native_pool = None;
    let refused = record_create_debts(&steps, &mut session, &damaged, &ctx, 5, calls());
    assert!(matches!(
        refused.await,
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(taken(&steps), Vec::<&str>::new());
    // A guard that cannot be activated leaves no Home debt.
    let refusing = CreateDebtCalls {
        activate_guard: |steps, _, _, _, _| {
            took(steps, "guard");
            Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::Conflict)) })
        },
        ..calls()
    };
    let refused = record_create_debts(&steps, &mut session, &managed, &ctx, 5, refusing);
    assert!(refused.await.is_err());
    assert_eq!(taken(&steps), ["guard"]);
}
