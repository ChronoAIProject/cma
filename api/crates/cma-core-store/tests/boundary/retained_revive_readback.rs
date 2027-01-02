use cma_kit_mongo::transactions::CommitResolution;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::OpExecPhase;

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

fn runtime_target() -> QuiescenceTarget {
    QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        home_identity: "home-a".into(),
    }
}

fn allocation_target() -> QuiescenceTarget {
    QuiescenceTarget::Allocation {
        allocation_id: "allocation-a".into(),
        claim: None,
        controller: None,
    }
}

#[test]
fn a_revive_terminal_row_requires_its_exact_lease_and_receipt() {
    use cma_core_store::retained_provider_readback::revive_terminal_receipt_matches;
    use mongodb::bson::{doc, Bson};

    let receipt = doc! {"op_fence": 7_i64, "sha256": "expected"};
    let lease = doc! {"op_fence": 7_i64, "op_id": "revive-a", "op_kind": "revive_sandbox", "phase": "executing"};
    let replay = doc! {
        "_id": "sandbox-a", "op_lease.op_fence": 7_i64,
        "op_lease.op_id": "revive-a", "op_lease.op_kind": "revive_sandbox",
        "op_terminal_result": &receipt,
    };
    let mutation = doc! {"$set": {"status": "active", "op_committed_phase": "executing"}};
    let valid = doc! {
        "_id": "sandbox-a", "op_lease": &lease, "op_terminal_result": &receipt,
        "status": "active", "record": {"status": "active"}, "op_committed_phase": "executing",
    };
    assert!(revive_terminal_receipt_matches(&valid, &replay, &mutation));
    let mut mixed = valid.clone();
    mixed.get_document_mut("op_lease").unwrap().insert("op_fence", 7_i32);
    assert!(revive_terminal_receipt_matches(&mixed, &replay, &mutation));
    mixed.get_document_mut("op_terminal_result").unwrap().insert("op_fence", 7_i32);
    assert!(revive_terminal_receipt_matches(&mixed, &replay, &mutation));

    for (path, fields) in [
        ("op_lease", &lease),
        ("op_terminal_result", &receipt),
    ] {
        let mut row = valid.clone();
        row.insert(path, vec![fields.clone()]);
        assert!(!revive_terminal_receipt_matches(&row, &replay, &mutation));
        row.remove(path);
        assert!(!revive_terminal_receipt_matches(&row, &replay, &mutation));
    }
    for (document, key, wrong) in [
        ("op_lease", "op_id", Bson::from("revive-b")),
        ("op_lease", "op_id", Bson::from(vec!["revive-a"])),
        ("op_lease", "op_kind", Bson::from("pause_sandbox")),
        ("op_lease", "op_fence", Bson::from(8_i64)),
        ("op_lease", "op_fence", Bson::from(7.0)),
        ("op_terminal_result", "op_fence", Bson::from(8_i32)),
        ("op_terminal_result", "op_fence", Bson::from(7.0)),
        ("op_terminal_result", "sha256", Bson::from("different")),
        ("op_terminal_result", "sha256", Bson::from(vec!["expected"])),
        ("op_terminal_result", "extra", Bson::Null),
        ("record", "status", Bson::from("paused")),
        ("op_lease", "phase", Bson::from("fencing_rollback")),
    ] {
        let mut row = valid.clone();
        row.get_document_mut(document).unwrap().insert(key, wrong);
        assert!(!revive_terminal_receipt_matches(&row, &replay, &mutation), "{document}.{key}");
    }
    for (field, wrong) in [
        ("status", Bson::from(vec!["active"])),
        ("op_committed_phase", Bson::from("fencing_rollback")),
    ] {
        let mut row = valid.clone();
        row.insert(field, wrong);
        assert!(!revive_terminal_receipt_matches(&row, &replay, &mutation), "{field}");
    }
    let mut foreign = valid;
    foreign.insert("_id", "sandbox-b");
    assert!(!revive_terminal_receipt_matches(&foreign, &replay, &mutation));
}

#[test]
fn a_target_of_another_operation_reads_no_row() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::{
        retained_target, RetainedTarget,
    };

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
fn a_retained_row_needs_both_counters_and_its_target() {
    use cma_core_store::retained_provider_readback::provider_row_matches_target;
    use mongodb::bson::doc;

    let row = doc! { "op_attempt": 2_i32, "runtime_generation": 7_i64 };
    let target = runtime_target();
    let same = |left: &QuiescenceTarget, right: &QuiescenceTarget| left == right;
    assert!(provider_row_matches_target(&row, (2, 7), Some(&target), &target, same));
    assert!(!provider_row_matches_target(
        &row, (2, 7), Some(&allocation_target()), &target, same,
    ));
    for expected in [(1, 7), (2, 8)] {
        assert!(!provider_row_matches_target(&row, expected, Some(&target), &target, |_, _| {
            panic!("a stale counter must stop before comparing the target")
        }));
    }
    assert!(!provider_row_matches_target(&row, (2, 7), None, &target, |_, _| {
        panic!("an absent target must not be compared")
    }));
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
fn a_snapshot_accepts_only_a_renewal_of_its_lease() {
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
fn a_readback_replays_only_the_original_confirmed_value() {
    use cma_core_store::retained_provider_readback::settlement_rules::retained_readback_replay;

    for evidence in [None, Some((true, None)), Some((true, Some(true)))] {
        assert_eq!(
            retained_readback_replay(evidence, "original value", "commit unavailable"),
            Ok(Confirmed::Replayed("original value"))
        );
    }
    for evidence in [(false, None), (false, Some(true)), (true, Some(false))] {
        assert_eq!(
            retained_readback_replay(Some(evidence), "original value", "commit unavailable"),
            Err("commit unavailable")
        );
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
            &resource, "sandbox-a", observed, purpose, proposed, kind,
            OpExecPhase::FencingRollback, generations,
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
fn retained_permit_commit_requires_every_expected_value() {
    use cma_core_store::retained_provider_readback::settlement_rules::retained_permit_commit_matches;

    assert!(retained_permit_commit_matches(None));
    assert!(retained_permit_commit_matches(Some((true, None))));
    assert!(retained_permit_commit_matches(Some((true, Some(true)))));
    assert!(!retained_permit_commit_matches(Some((true, Some(false)))));
    assert!(!retained_permit_commit_matches(Some((false, None))));
    assert!(!retained_permit_commit_matches(Some((false, Some(true)))));
    assert!(!retained_permit_commit_matches(Some((false, Some(false)))));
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

#[test]
fn revive_input_generation_is_exact() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::revive_input_generation_matches;

    assert!(revive_input_generation_matches(0, 0));
    assert!(revive_input_generation_matches(7, 7));
    assert!(revive_input_generation_matches(u64::MAX, u64::MAX));
    assert!(!revive_input_generation_matches(6, 7));
    assert!(!revive_input_generation_matches(8, 7));
}

#[test]
fn revive_worktree_needs_current_agent_assignment() {
    use cma_core_store::retained_provider_readback::revive_readback_rules::revive_worktree_assignment_matches;
    use cma_sandbox_domain::status::WorktreeStatus;

    assert!(revive_worktree_assignment_matches(
        WorktreeStatus::Ready,
        Some("agent-a"),
        "agent-a"
    ));
    assert!(!revive_worktree_assignment_matches(
        WorktreeStatus::Ready,
        Some("agent-ab"),
        "agent-a"
    ));
    assert!(!revive_worktree_assignment_matches(
        WorktreeStatus::Ready,
        None,
        "agent-a"
    ));
    for status in [
        WorktreeStatus::Creating,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
        WorktreeStatus::Removed,
    ] {
        assert!(!revive_worktree_assignment_matches(
            status,
            Some("agent-a"),
            "agent-a"
        ));
    }
}
