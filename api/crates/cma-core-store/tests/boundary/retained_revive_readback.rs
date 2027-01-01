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
use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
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
        quiescence_target: allocation_target(),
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
        retained_read_guard(
            &OperationResource::Sandbox,
            MajorOpKind::ReviveSandbox,
            MajorOpKind::ReviveSandbox,
            OpExecPhase::Executing
        ),
        RetainedReadGuard::BeforeDeadline
    ));
    assert!(matches!(
        retained_read_guard(
            &OperationResource::Sandbox,
            MajorOpKind::ReviveSandbox,
            MajorOpKind::ReviveSandbox,
            OpExecPhase::FencingRollback
        ),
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

    use cma_core_store::retained_provider_readback::revive_readback_rules::compared_lease;

    let admitted = revive_lease();
    let mut current = admitted.clone();
    current.lease_until_ms += 1;
    assert_eq!(
        compared_lease(Some(&admitted), Some(&current)),
        Some(&current)
    );
    current.op_fence += 1;
    assert_eq!(
        compared_lease(Some(&admitted), Some(&current)),
        Some(&admitted)
    );
    current = admitted.clone();
    current.lease_until_ms -= 1;
    assert_eq!(
        compared_lease(Some(&admitted), Some(&current)),
        Some(&admitted)
    );
    assert_eq!(compared_lease(Some(&admitted), None), Some(&admitted));
    assert_eq!(compared_lease(None, Some(&current)), None);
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

    assert!(retained_target(MajorOpKind::PauseSandbox, &allocation_target(), 7).is_none());
    assert!(retained_target(MajorOpKind::ReviveSandbox, &runtime_target(), 7).is_none());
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
    assert!(!stored_target_matches(None, &requested, |_, _| {
        panic!("an unreadable target has nothing to compare")
    }));
    assert!(!stored_target_matches(
        Some(&allocation_target()),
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

#[test]
fn a_row_needs_its_counters_before_its_target() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::retained_row_matches;
    use cma_core_store::retained_provider_readback::rules::StoredCounter::{Missing, Signed};

    let row = |generation, stored, requested: u8| {
        let mut compared = 0;
        let own = retained_row_matches(
            (Missing, generation),
            (0, 7),
            stored,
            requested,
            |left, right| {
                compared += 1;
                left == right
            },
        );
        (own, compared)
    };
    assert_eq!(row(Signed(7), Some(1), 1), (true, 1));
    assert_eq!(row(Signed(7), Some(2), 1), (false, 1));
    assert_eq!(row(Signed(7), None, 1), (false, 0));
    assert_eq!(row(Signed(6), Some(1), 1), (false, 0));
}

#[test]
fn an_unlaunched_source_has_no_launch_evidence() {
    use cma_core_store::retained_provider_readback::revive_readback::without_launch_evidence;

    assert_eq!(
        without_launch_evidence(),
        doc! {
            "op_runtime_transition_permit": {"$exists": false},
            "op_revive_dispatch": {"$exists": false},
            "op_revive_rollback_suspend_permit": {"$exists": false},
        }
    );
}

fn allocation_target() -> QuiescenceTarget {
    QuiescenceTarget::Allocation {
        allocation_id: "allocation-a".into(),
        claim: None,
        controller: None,
    }
}

#[test]
fn a_retained_row_needs_both_counters_and_its_target() {
    use cma_core_store::retained_provider_readback::provider_row_matches_target;
    use mongodb::bson::doc;

    let row = doc! { "op_attempt": 2_i32, "runtime_generation": 7_i64 };
    let target = runtime_target();
    let same = |left: &QuiescenceTarget, right: &QuiescenceTarget| left == right;
    assert!(provider_row_matches_target(
        &row,
        (2, 7),
        Some(&target),
        &target,
        same
    ));
    assert!(!provider_row_matches_target(
        &row,
        (2, 7),
        Some(&allocation_target()),
        &target,
        same,
    ));
    for expected in [(1, 7), (2, 8)] {
        assert!(!provider_row_matches_target(
            &row,
            expected,
            Some(&target),
            &target,
            |_, _| { panic!("a stale counter must stop before comparing the target") }
        ));
    }
    assert!(!provider_row_matches_target(
        &row,
        (2, 7),
        None,
        &target,
        |_, _| { panic!("an absent target must not be compared") }
    ));
}

#[test]
fn the_read_guard_requires_the_named_operation() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::{
        retained_read_guard, RetainedReadGuard,
    };

    let sandbox = OperationResource::Sandbox;
    let pause = MajorOpKind::PauseSandbox;
    let revive = MajorOpKind::ReviveSandbox;
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        for resource in [
            OperationResource::Agent("agent-a".into()),
            OperationResource::Workspace("workspace-a".into()),
        ] {
            assert!(matches!(
                retained_read_guard(&resource, pause, pause, phase),
                RetainedReadGuard::Refused
            ));
        }
        assert!(matches!(
            retained_read_guard(&sandbox, pause, revive, phase),
            RetainedReadGuard::Refused
        ));
    }
    assert!(matches!(
        retained_read_guard(&sandbox, pause, pause, OpExecPhase::Executing),
        RetainedReadGuard::BeforeDeadline
    ));
    assert!(matches!(
        retained_read_guard(&sandbox, revive, revive, OpExecPhase::FencingRollback),
        RetainedReadGuard::PhaseOnly
    ));
}

#[test]
fn retained_provider_readback_keeps_original_counter_shape() {
    use cma_core_store::retained_provider_readback::rules::{
        retained_provider_counters_match as same, StoredCounter::*,
    };

    assert!(same(Signed(2), Signed(7), 2, 7));
    assert!(!same(Signed(2), Signed(7), 3, 7));
    assert!(!same(Signed(2), Signed(7), 2, 8));
    assert!(same(Missing, Signed(7), 0, 7));
    assert!(!same(Missing, Missing, 0, 0));
    assert!(!same(InvalidType, Signed(7), 0, 7));
    assert!(!same(Missing, Signed(-1), 0, 0));
    assert!(!same(Signed(-1), Signed(7), 0, 7));
    assert!(same(
        Signed(i64::from(u32::MAX)),
        Signed(i64::MAX),
        u32::MAX,
        i64::MAX as u64
    ));
}

#[test]
fn terminal_commit_requires_its_actual_publication_data() {
    use cma_core_store::retained_provider_readback::settlement_rules::{staged_terminal, StagedTerminal};

    assert!(matches!(
        staged_terminal(Ok::<_, u8>(Confirmed::Applied(())), Some(7)),
        StagedTerminal::Commit(7)
    ));
    assert!(matches!(
        staged_terminal(Ok::<_, u8>(Confirmed::Applied(())), None::<u64>),
        StagedTerminal::Abort(Ok(Confirmed::Applied(())))
    ));
    assert!(matches!(
        staged_terminal(Ok::<_, u8>(Confirmed::Replayed(())), Some(7)),
        StagedTerminal::Abort(Ok(Confirmed::Replayed(())))
    ));
    assert!(matches!(
        staged_terminal(Err(4), Some(7)),
        StagedTerminal::Abort(Err(4))
    ));
}

#[test]
fn only_an_applied_write_is_committed() {
    use cma_core_store::retained_provider_readback::settlement_rules::{staged_write, StagedWrite};

    assert!(matches!(
        staged_write(Ok::<_, u8>(Confirmed::Applied(7))),
        StagedWrite::Commit(7)
    ));
    assert!(matches!(
        staged_write(Ok::<_, u8>(Confirmed::Replayed(8))),
        StagedWrite::Abort(Ok(Confirmed::Replayed(8)))
    ));
    assert!(matches!(
        staged_write(Ok::<Confirmed<u8>, u8>(Confirmed::StaleFence)),
        StagedWrite::Abort(Ok(Confirmed::StaleFence))
    ));
    assert!(matches!(
        staged_write(Ok::<Confirmed<u8>, u8>(Confirmed::Superseded)),
        StagedWrite::Abort(Ok(Confirmed::Superseded))
    ));
    assert!(matches!(
        staged_write::<u8, _>(Err("original failure")),
        StagedWrite::Abort(Err("original failure"))
    ));
}

#[test]
fn only_an_unknown_commit_is_read_back() {
    use cma_core_store::retained_provider_readback::settlement_rules::{
        settled_commit, SettledCommit,
    };
    assert!(matches!(
        settled_commit(CommitResolution::<u8>::Committed),
        SettledCommit::Applied
    ));
    assert!(matches!(
        settled_commit(CommitResolution::Unknown(1)),
        SettledCommit::ReadBack(1)
    ));
    // A retry must not send the same provider request again.
    for commit in [CommitResolution::Retry(1), CommitResolution::Failed(1)] {
        assert!(matches!(
            settled_commit(commit),
            SettledCommit::Unavailable(1)
        ));
    }
}

#[test]
fn retained_forward_permit_binds_provider_authority() {
    use cma_core_store::retained_provider_readback::rules::{
        provider_permit_matches, ExpectedProviderPermit, PermitAction, ProviderPermit,
    };

    let expected = ExpectedProviderPermit {
        operation_id: "pause-operation",
        action: PermitAction::Suspend,
        runtime_id: "retained-runtime",
        generation: Some(9),
        controller_uid: "controller-a",
    };
    fn original() -> ProviderPermit<'static> {
        ProviderPermit {
            operation_id: "pause-operation",
            action: PermitAction::Suspend,
            runtime_id: "retained-runtime",
            generation: 9,
            controller_uid: "controller-a",
            resource_version: "v07",
        }
    }

    assert!(provider_permit_matches(&original(), &expected));
    for changed in [
        ProviderPermit {
            operation_id: "different-operation",
            ..original()
        },
        ProviderPermit {
            action: PermitAction::Resume,
            ..original()
        },
        ProviderPermit {
            runtime_id: "older-runtime",
            ..original()
        },
        ProviderPermit {
            generation: 8,
            ..original()
        },
        ProviderPermit {
            controller_uid: "controller-b",
            ..original()
        },
        ProviderPermit {
            resource_version: "",
            ..original()
        },
    ] {
        assert!(!provider_permit_matches(&changed, &expected));
    }
    assert!(!provider_permit_matches(
        &original(),
        &ExpectedProviderPermit {
            generation: None,
            ..expected
        },
    ));
}

#[test]
fn each_retained_operation_has_its_own_permit() {
    use cma_core_store::retained_provider_readback::rules::PermitAction;
    use cma_core_store::retained_provider_readback::transition_permit_rules::{
        retained_permit_route, PermitGeneration, PermitPurpose, PermitRuntime,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let pause = retained_permit_route(
        PermitPurpose::Forward,
        MajorOpKind::PauseSandbox,
        OpExecPhase::Executing,
        8,
        9,
    )
    .unwrap();
    assert_eq!(pause.status, SandboxStatus::Pausing);
    assert_eq!(pause.source, PermitRuntime::Current);
    assert!(matches!(pause.action, PermitAction::Suspend));
    assert_eq!(pause.effect, "pause.suspend");
    assert_eq!(pause.field, "op_runtime_transition_permit");
    assert_eq!(pause.generation, PermitGeneration::Source);

    let route = |phase, generation| {
        retained_permit_route(
            PermitPurpose::ReviveRollback,
            MajorOpKind::ReviveSandbox,
            phase,
            generation,
            9,
        )
    };
    assert!(route(OpExecPhase::FencingRollback, 8).is_none());
    assert!(route(OpExecPhase::FencingRollback, 10).is_none());
    assert!(route(OpExecPhase::Executing, 9).is_none());
    let rollback = route(OpExecPhase::FencingRollback, 9).unwrap();
    assert_eq!(rollback.field, "op_revive_rollback_suspend_permit");
    assert_eq!(rollback.source, PermitRuntime::Suspended);
    assert_eq!(rollback.generation, PermitGeneration::Operation);
}

#[test]
fn a_permit_requires_both_the_route_and_request() {
    use cma_core_store::retained_provider_readback::transition_permit_rules::{
        qualified_permit_route, PermitPurpose,
    };

    let resource = OperationResource::Sandbox;
    let select = |observed, purpose, proposed, kind, generations| {
        qualified_permit_route(
            &resource,
            "sandbox-a",
            observed,
            purpose,
            proposed,
            kind,
            OpExecPhase::FencingRollback,
            generations,
        )
    };
    let pause = MajorOpKind::PauseSandbox;
    let revive = MajorOpKind::ReviveSandbox;
    let forward = PermitPurpose::Forward;
    let rollback = PermitPurpose::ReviveRollback;
    let read = select("sandbox-a", forward, None, pause, (7, 7)).unwrap();
    assert_eq!(read.effect, "pause.suspend");
    assert!(select("sandbox-a", forward, Some(&7), pause, (7, 7)).is_none());
    assert!(select("sandbox-b", forward, None, pause, (7, 7)).is_none());
    assert!(select("sandbox-a", rollback, Some(&7), revive, (7, 8)).is_none());
    let current = select("sandbox-a", rollback, Some(&8), revive, (8, 8)).unwrap();
    assert_eq!(current.field, "op_revive_rollback_suspend_permit");
}

#[test]
fn a_fenced_operation_cannot_propose_its_forward_permit() {
    use cma_core_store::retained_provider_readback::transition_permit_rules::{
        retained_permit_request, PermitPurpose,
    };
    use cma_operation_runner::fenced_timeout::OperationResource;

    let forward = |resource, requested, proposed, phase| {
        retained_permit_request(
            resource,
            "sandbox-a",
            requested,
            PermitPurpose::Forward,
            proposed,
            phase,
        )
    };
    let sandbox = OperationResource::Sandbox;
    let fenced = OpExecPhase::FencingRollback;
    assert!(forward(&sandbox, "sandbox-a", None, fenced));
    assert!(!forward(&sandbox, "sandbox-a", Some(&9u64), fenced));
    assert!(forward(
        &sandbox,
        "sandbox-a",
        Some(&9),
        OpExecPhase::Executing
    ));
    assert!(!forward(&sandbox, "sandbox-b", None, fenced));
    assert!(!forward(
        &OperationResource::Agent("agent-a".into()),
        "sandbox-a",
        None,
        fenced
    ));
}

#[test]
fn only_an_executing_operation_can_still_dispatch() {
    use cma_core_store::retained_provider_readback::transition_permit_rules::dispatch_open;

    assert!(dispatch_open(OpExecPhase::Executing));
    assert!(!dispatch_open(OpExecPhase::FencingRollback));
}

#[test]
fn a_stored_forward_permit_never_changes() {
    use cma_core_store::retained_provider_readback::transition_permit_rules::{
        stored_permit_use, PermitPurpose, StoredPermitUse,
    };

    let no_compare = |_: &str, _: &str| panic!("forward replay does not compare a replacement");
    let same = |stored: &str, proposed: &str| stored == proposed;
    assert_eq!(
        stored_permit_use(PermitPurpose::Forward, Some("v7"), Some("v8"), no_compare),
        StoredPermitUse::Replay
    );
    assert_eq!(
        stored_permit_use(PermitPurpose::Forward, None, Some("v8"), no_compare),
        StoredPermitUse::Reserve
    );
    assert_eq!(
        stored_permit_use(PermitPurpose::ReviveRollback, Some("v7"), None, no_compare),
        StoredPermitUse::Replay
    );
    assert_eq!(
        stored_permit_use(PermitPurpose::ReviveRollback, Some("v7"), Some("v7"), same),
        StoredPermitUse::Replay
    );
    assert_eq!(
        stored_permit_use(PermitPurpose::ReviveRollback, Some("v7"), Some("v8"), same),
        StoredPermitUse::Replace
    );
}
