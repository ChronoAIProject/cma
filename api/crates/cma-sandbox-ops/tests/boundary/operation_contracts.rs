use cma_sandbox_ops::operation_rules::*;

#[test]
fn replaced_runtime_rule() {
    let result = replaced_runtime("retiring native runtime process was replaced");
    assert!(result);
    let result = replaced_runtime("retiring native runtime process was replaced (other)");
    assert!(!result);
}

#[test]
fn published_probe_rule() {
    let result = published_probe(100, 130, 30);
    assert!(result);
    let result = published_probe(100, 129, 30);
    assert!(!result);
    let result = published_probe(100, 1, 30);
    assert!(!result);
}

#[test]
fn acquisition_delay_rule() {
    let result = acquisition_delay(true, Some(8), false);
    assert!(result == 16);
    let result = acquisition_delay(true, Some(8), true);
    assert!(result == 4);
    let result = acquisition_delay(false, Some(8), false);
    assert!(result == 0);
}

#[test]
fn observation_progress_rule() {
    let result = observation_progress((8, 10), (9, 10));
    assert!(result);
    let result = observation_progress((8, 10), (9, 9));
    assert!(!result);
}

#[test]
fn cleanup_lease_rule() {
    let result = cleanup_lease("holder", "holder", 7, 7, true);
    assert!(result);
    let result = cleanup_lease("holder", "holder", 0, 0, true);
    assert!(!result);
    let result = cleanup_lease("holder", "holder", 7, 7, false);
    assert!(!result);
}

#[test]
fn batch_slot_rule() {
    let result = batch_slot(false, 7, 8);
    assert!(result);
    let result = batch_slot(true, 7, 8);
    assert!(!result);
    let result = batch_slot(false, 8, 8);
    assert!(!result);
}

#[test]
fn binding_retry_rule() {
    let result = binding_retry(5);
    assert!(result == 300);
    let result = binding_retry(4);
    assert!(result == 240);
    let result = binding_retry(0);
    assert!(result == 30);
}

#[test]
fn direct_retry_rule() {
    let result = direct_retry(5);
    assert!(result == 5000);
    let result = direct_retry(4);
    assert!(result == 2000);
    let result = direct_retry(0);
    assert!(result == 250);
}

#[test]
fn manual_update_rule() {
    let result = manual_update(
        Some("retained"),
        Some(QueuedUpdate {
            target: "queued",
            started: false,
            failed: false,
        }),
        true,
        false,
        false,
        true,
    );
    assert!(match result {
        ManualUpdate::Schedule { target, followup } => followup && target == "retained",
        _ => false,
    });
    let result = manual_update(
        None,
        Some(QueuedUpdate {
            target: "queued",
            started: false,
            failed: true,
        }),
        false,
        true,
        false,
        true,
    );
    assert!(result == ManualUpdate::AlreadyActiveOrOpen);
    let result = manual_update(Some("retained"), None, false, true, false, true);
    assert!(result == ManualUpdate::None);
}

#[test]
fn runtime_hold_rule() {
    let result = runtime_hold("agent_runtime_ledger_hold");
    assert!(result == RuntimeHold::Ledger);
    let result = runtime_hold("agent_runtime_startup_hold");
    assert!(result == RuntimeHold::Startup);
    let result = runtime_hold("agent_runtime_ledger_hold: detail");
    assert!(result == RuntimeHold::Other);
}

#[test]
fn skill_locator_rule() {
    let result = skill_locator(2048, "https", true, true, true, true);
    assert!(result);
    let result = skill_locator(18, "https", true, true, true, false);
    assert!(!result);
    let result = skill_locator(2049, "https", true, true, true, true);
    assert!(!result);
}

#[test]
fn retire_binding_hold_rule() {
    let result = retire_binding_hold(9, 9, true, true, true, true, true);
    assert!(result);
    let result = retire_binding_hold(9, 10, true, true, true, true, false);
    assert!(!result);
    let result = retire_binding_hold(11, 10, true, true, true, true, true);
    assert!(!result);
}

#[test]
fn turn_custody_rule() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

    let prior =
        ActiveOpLease::successor(None, "prior".into(), MajorOpKind::Turn, "member".into(), 0)
            .unwrap();
    let observed = ActiveOpLease::successor(
        Some(&prior),
        "op".into(),
        MajorOpKind::Turn,
        "member".into(),
        0,
    )
    .unwrap();
    let compare = |current: &ActiveOpLease| turn_custody(Some(&observed), Some(current));
    assert!(turn_custody(None, None));
    assert!(!turn_custody(Some(&observed), None));
    assert!(!turn_custody(None, Some(&observed)));
    assert!(compare(&observed));

    let mut renewed = observed.clone();
    renewed.lease_until_ms += 50;
    assert!(compare(&renewed));
    assert!(!turn_custody(Some(&renewed), Some(&observed)));

    let mut explicit = serde_json::to_value(&renewed).unwrap();
    explicit["admitted_fence"] = observed.op_fence.into();
    let explicit_origin: ActiveOpLease = serde_json::from_value(explicit.clone()).unwrap();
    assert!(compare(&explicit_origin));

    explicit["admitted_fence"] = prior.op_fence.into();
    let wrong_origin: ActiveOpLease = serde_json::from_value(explicit).unwrap();
    assert!(!compare(&wrong_origin));

    let mut wrong_kind = renewed.clone();
    wrong_kind.op_kind = MajorOpKind::StartAgent;
    let mut wrong_phase = renewed.clone();
    wrong_phase.phase = OpExecPhase::FencingRollback;
    let mut wrong_operation = renewed.clone();
    wrong_operation.op_id = "foreign".into();
    let mut wrong_fence = renewed.clone();
    wrong_fence.op_fence += 1;
    let mut wrong_owner = renewed.clone();
    wrong_owner.owner_member = "foreign".into();
    let mut wrong_deadline = renewed;
    wrong_deadline.deadline_at_ms += 1;
    for changed in [
        wrong_kind,
        wrong_phase,
        wrong_operation,
        wrong_fence,
        wrong_owner,
        wrong_deadline,
    ] {
        assert!(!compare(&changed), "accepted changed custody: {changed:?}");
    }
}

#[test]
fn first_dispatch_rule() {
    let result = first_dispatch(FirstDispatch::New {
        ready: true,
        no_active_turns: true,
        queued: true,
        validated: true,
        identity: DispatchIdentity {
            origin: "o",
            text: "prompt",
            digest: "digest",
            attempt: 0,
            recovery_generation: 0,
            dispatch_generation: 1,
            fence_sequence: 0,
            turn_sequence: None,
        },
    });
    assert!(!result);
    let result = first_dispatch(FirstDispatch::New {
        ready: true,
        no_active_turns: true,
        queued: true,
        validated: true,
        identity: DispatchIdentity {
            origin: "o",
            text: "prompt",
            digest: "digest",
            attempt: 0,
            recovery_generation: 0,
            dispatch_generation: 0,
            fence_sequence: 0,
            turn_sequence: None,
        },
    });
    assert!(result);
    let result = first_dispatch(FirstDispatch::Removed);
    assert!(!result);
}

#[test]
fn recovery_identity_rule() {
    let result = recovery_identity(
        RecoveryIdentity {
            agent: "a",
            owner: "o",
            created_at: "t",
            revision: 7,
            last_seq: 8,
            conversation: Some("c"),
            runtime_generation: Some(1),
            active_turn: Some(2),
            operation_fence: 4,
        },
        RecoveryIdentity {
            agent: "a",
            owner: "o",
            created_at: "t",
            revision: 8,
            last_seq: 9,
            conversation: Some("c"),
            runtime_generation: Some(1),
            active_turn: Some(2),
            operation_fence: 5,
        },
        true,
    );
    assert!(!result);
    let result = recovery_identity(
        RecoveryIdentity {
            agent: "a",
            owner: "o",
            created_at: "t",
            revision: 7,
            last_seq: 8,
            conversation: Some("c"),
            runtime_generation: Some(1),
            active_turn: Some(2),
            operation_fence: 4,
        },
        RecoveryIdentity {
            agent: "a",
            owner: "o",
            created_at: "t",
            revision: 8,
            last_seq: 9,
            conversation: Some("c"),
            runtime_generation: Some(1),
            active_turn: Some(2),
            operation_fence: 4,
        },
        true,
    );
    assert!(result);
}

#[test]
fn alias_protection_rule() {
    assert!(runtime_protection(false, true));
    assert!(!runtime_protection(false, false));
    assert!(home_protection(false, false, true, false));
    assert!(home_protection(false, false, false, true));
    assert!(!home_protection(false, false, false, false));
    assert!(claim_protection(false, true, false));
    assert!(!claim_protection(false, false, false));
}

#[test]
fn cleanup_operation_rule() {
    assert!(cleanup_operation(
        CleanupAction::Delete,
        Some((true, CleanupAction::Delete))
    ));
    assert!(!cleanup_operation(
        CleanupAction::Delete,
        Some((true, CleanupAction::Stop))
    ));
    assert!(!cleanup_operation(CleanupAction::Delete, None));
}
