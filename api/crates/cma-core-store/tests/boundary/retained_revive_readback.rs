use super::retained_decisions::sandbox;
use cma_core_store::retained_provider_readback::revive_readback::{
    retained_snapshot_matches, RetainedReviveRecords,
};
use cma_core_store::retained_provider_readback::revive_readback_rules::{
    reopen_deletions, retained_read_guard, revive_generation_pinned, revive_slot_ready,
    ReopenDeletions, RetainedReadGuard,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget};
use cma_sandbox_domain::{status::WorktreeStatus, OpExecPhase};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, Sandbox};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Document};
use mongodb::{options::ClientOptions, Client, ClientSession, Database};
use std::time::Duration;

/// These reads must end before any stored row is decoded.
pub(super) struct NoRows;

impl RetainedReviveRecords for NoRows {
    fn decode_sandbox(&self, _row: &Document) -> Result<Sandbox, SandboxStoreError> {
        panic!("no Sandbox row was read")
    }

    fn decode_agent(&self, _row: &Document) -> Result<Agent, SandboxStoreError> {
        panic!("no Agent row was read")
    }

    fn pending_deletions<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _sandbox: &'a Sandbox,
        _op_fence: u64,
    ) -> futures_util::future::BoxFuture<'a, Result<Vec<RetainedDirectoryTombstone>, ApplyError>>
    {
        panic!("no deletion was read")
    }
}

async fn unreachable_database() -> Database {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    Client::with_options(options).unwrap().database("cma")
}

pub(super) async fn unreachable_store() -> CoreStore {
    CoreStore::new(unreachable_database().await)
}

/// The database, its store and a session of the same client.
pub(super) async fn unreachable_session() -> (Database, CoreStore, ClientSession) {
    let database = unreachable_database().await;
    let session = database.client().start_session().await.unwrap();
    (database.clone(), CoreStore::new(database), session)
}

fn revive_lease() -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "revive-a".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        0,
    )
    .unwrap()
}

pub(super) fn revive() -> OperationContext {
    OperationContext {
        sandbox_id: sandbox().id,
        resource: OperationResource::Sandbox,
        lease: revive_lease(),
        owner_epoch: 3,
        runtime_generation: 7,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation-a".into(),
            claim: None,
            controller: None,
        },
    }
}

#[tokio::test]
async fn another_operation_is_refused_before_any_read() {
    let store = unreachable_store().await;
    let mut agent = revive();
    agent.resource = OperationResource::Agent("agent-a".into());
    let mut pause = revive();
    pause.lease.op_kind = MajorOpKind::PauseSandbox;
    for refused in [&agent, &pause] {
        assert!(store
            .read_retained_revive_inputs(&NoRows, refused)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.read_retained_revive_lease(&NoRows, refused).await,
            Ok(None)
        );
        assert_eq!(
            store.read_revive_unlaunched_source(&NoRows, refused).await,
            Ok(None)
        );
    }
    let mut rollback = revive();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    assert!(store
        .read_retained_revive_inputs(&NoRows, &rollback)
        .await
        .unwrap()
        .is_none());

    // The admitted reads reach the driver, also during rollback.
    for admitted in [&revive(), &rollback] {
        assert!(matches!(
            store
                .read_retained_provider_row(
                    &NoRows,
                    admitted,
                    MajorOpKind::ReviveSandbox,
                    SandboxStatus::Reviving,
                    doc! {},
                )
                .await,
            Err(SandboxStoreError::Unavailable(_))
        ));
    }
    assert!(matches!(
        store.read_retained_revive_inputs(&NoRows, &revive()).await,
        Err(SandboxStoreError::Unavailable(_))
    ));

    assert!(matches!(
        retained_read_guard(true, true, OpExecPhase::Executing),
        RetainedReadGuard::BeforeDeadline
    ));
    assert!(matches!(
        retained_read_guard(true, true, OpExecPhase::FencingRollback),
        RetainedReadGuard::PhaseOnly
    ));
}

#[test]
fn a_reopened_batch_keeps_its_generation_deletions_and_worktrees() {
    assert!(revive_generation_pinned(7, 7));
    assert!(!revive_generation_pinned(8, 7));
    assert!(!revive_generation_pinned(6, 7));

    assert!(matches!(
        reopen_deletions(Some("dispatched")),
        ReopenDeletions::Dispatched("dispatched")
    ));
    assert!(matches!(
        reopen_deletions(None::<&str>),
        ReopenDeletions::Pending
    ));

    assert!(revive_slot_ready(
        WorktreeStatus::Ready,
        Some("agent-a"),
        "agent-a"
    ));
    for (status, owner) in [
        (WorktreeStatus::Ready, Some("agent-b")),
        (WorktreeStatus::Ready, None),
        (WorktreeStatus::Creating, Some("agent-a")),
        (WorktreeStatus::Removing, Some("agent-a")),
        (WorktreeStatus::Failed, Some("agent-a")),
    ] {
        assert!(!revive_slot_ready(status, owner, "agent-a"));
    }
}

#[test]
fn a_snapshot_accepts_only_a_renewal_of_its_lease() {
    let mut expected = sandbox();
    expected.hydrate_operation_lease(Some(revive_lease()));
    let read = |stored: ActiveOpLease| {
        let mut actual = sandbox();
        actual.hydrate_operation_lease(Some(stored));
        retained_snapshot_matches(&doc! {}, &expected, |_| Ok(actual.clone())).unwrap()
    };
    let mut renewed = revive_lease();
    assert!(read(renewed.clone()));
    renewed.lease_until_ms += 1;
    assert!(read(renewed.clone()));
    let mut shortened = revive_lease();
    shortened.lease_until_ms -= 1;
    assert!(!read(shortened));
    renewed.op_fence += 1;
    assert!(!read(renewed));

    let mut changed = expected.clone();
    changed.revision += 1;
    assert!(
        !retained_snapshot_matches(&doc! {}, &expected, |_| Ok(changed.clone())).unwrap(),
        "every other stored field must be unchanged"
    );
}

#[test]
fn a_revive_publication_needs_its_own_dispatch() {
    use cma_core_store::retained_provider_readback::revive_readback::read_revive_authority;
    use layer2_core::sandbox::{RuntimeBinding, SandboxHomeRecovery};

    let mut source = sandbox();
    source.lifecycle.runtime_generation_high_water = 7;
    source.lifecycle.suspended_runtime = Some(Box::new(RuntimeBinding {
        boot_id: Some("stopped".into()),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(6),
        bound_at: "2026-09-05T00:00:00Z".into(),
    }));
    source.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: "home".into(),
        source_generation: 6,
        resume_pause: None,
    }));
    let row = doc! {
        "runtime_image": "image",
        "op_revive_dispatch": {
            "runtime_id": "runtime",
            "boot_id": "started",
            "home_identity": "home",
            "payload_sha256": "payload",
        },
    };
    let (read, dispatch) =
        read_revive_authority(&row, 7, "payload", |_| Ok(source.clone())).unwrap();
    assert_eq!(
        (read, dispatch.boot_id.as_str()),
        (source.clone(), "started")
    );
    for (generation, payload) in [(8, "payload"), (6, "payload"), (7, "other")] {
        assert!(matches!(
            read_revive_authority(&row, generation, payload, |_| Ok(source.clone())),
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
    // The dispatch is decoded before the Sandbox of its row.
    let undecoded = |_: &Document| panic!("the dispatch comes first");
    assert!(matches!(
        read_revive_authority(&doc! {}, 7, "payload", undecoded),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    assert!(matches!(
        read_revive_authority(&doc! { "op_revive_dispatch": {} }, 7, "payload", undecoded),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
}

fn runtime_target() -> QuiescenceTarget {
    QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        home_identity: "home-a".into(),
    }
}

#[tokio::test]
async fn a_target_of_another_operation_reads_no_row() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::{
        retained_target, RetainedTarget,
    };
    use cma_operation_runner::fenced_timeout::ProviderObjectVersion;

    let store = unreachable_store().await;
    let mut pause = revive();
    pause.lease.op_kind = MajorOpKind::PauseSandbox;
    let mut misplaced = revive();
    misplaced.quiescence_target = runtime_target();
    assert_eq!(
        store
            .read_revive_unlaunched_source(&NoRows, &misplaced)
            .await,
        Ok(None)
    );
    assert_eq!(
        store.read_pause_suspend_replay(&NoRows, &pause).await,
        Ok(None)
    );
    // The right target of each operation reaches the driver.
    pause.quiescence_target = runtime_target();
    assert!(matches!(
        store.read_pause_suspend_replay(&NoRows, &pause).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(matches!(
        store
            .read_revive_unlaunched_source(&NoRows, &revive())
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));

    let version = |uid: &str| ProviderObjectVersion {
        uid: uid.into(),
        resource_version: "3".into(),
    };
    let target = QuiescenceTarget::Allocation {
        allocation_id: "allocation-a".into(),
        claim: Some(version("claim-a")),
        controller: Some(version("controller-a")),
    };
    let Some(RetainedTarget::Revive(allocation)) =
        retained_target(MajorOpKind::ReviveSandbox, &target, 7)
    else {
        panic!("a Revive reads its allocation")
    };
    let claim = allocation.claim.unwrap();
    assert_eq!(
        (claim.uid, claim.resource_version, allocation.controller_uid),
        ("claim-a", "3", Some("controller-a"))
    );
    assert_eq!(
        (allocation.allocation_id, allocation.generation),
        ("allocation-a", 7)
    );
    let target = runtime_target();
    let Some(RetainedTarget::Pause(runtime)) =
        retained_target(MajorOpKind::PauseSandbox, &target, 7)
    else {
        panic!("a Pause reads its retained runtime")
    };
    assert_eq!(
        (runtime.runtime_id, runtime.boot_id, runtime.home_identity),
        ("runtime-a", "boot-a", "home-a")
    );
    assert!(retained_target(MajorOpKind::UpdateSandboxImage, &target, 7).is_none());
}

#[test]
fn a_row_needs_its_target_and_a_renewed_lease() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::{
        retained_custody, stored_target_matches, RetainedCustody,
    };

    let requested = runtime_target();
    let same = |stored: &QuiescenceTarget, requested: &QuiescenceTarget| stored == requested;
    assert!(stored_target_matches(
        Some(&runtime_target()),
        &requested,
        same
    ));
    assert!(!stored_target_matches(None, &requested, same));
    assert!(!stored_target_matches(
        Some(&revive().quiescence_target),
        &requested,
        same
    ));

    let admitted = revive_lease();
    let mut renewed = revive_lease();
    renewed.lease_until_ms += 1;
    assert!(matches!(
        retained_custody(Some(&renewed), &admitted),
        RetainedCustody::Held(lease) if *lease == renewed
    ));
    assert!(matches!(
        retained_custody(None, &admitted),
        RetainedCustody::Missing
    ));
    for change in [
        (|lease| lease.owner_member = "member-b".into()) as fn(&mut ActiveOpLease),
        |lease| lease.op_fence += 1,
        |lease| lease.phase = OpExecPhase::FencingRollback,
        |lease| lease.lease_until_ms -= 1,
    ] {
        let mut other = revive_lease();
        change(&mut other);
        assert!(matches!(
            retained_custody(Some(&other), &admitted),
            RetainedCustody::Superseded
        ));
    }
}
