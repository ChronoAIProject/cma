use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::sandbox::store::agent_restart_guard::{
    owner_restart_guard, RestartReceipt, RestartState,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn restart_checks_exact_custody_and_response() {
    let at = "2026-01-02T03:04:05Z";
    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::RestartAgent,
        "worker".into(),
        1000,
    )
    .unwrap();
    let mut other = lease.clone();
    other.lease_until_ms += 1;
    assert!(lease.same_retained_custody(&lease));
    assert!(!lease.same_retained_custody(&other));
    let mut stored = serde_json::to_value(&lease).unwrap();
    stored["admitted_fence"] = serde_json::json!(lease.op_fence);
    let explicit_origin: ActiveOpLease = serde_json::from_value(stored).unwrap();
    assert_eq!(
        lease.originating_fence(),
        explicit_origin.originating_fence()
    );
    assert!(!lease.same_retained_custody(&explicit_origin));

    let state = || RestartState {
        status: AgentStatus::Restarting,
        held_lease: Some(&lease),
        fence: lease.op_fence,
        agent_id: "agent",
        conversation_id: Some("retained"),
        runtime_generation: Some(4),
        active_turn: None,
        stop_requested: false,
        updated_at: at,
    };
    let response = || RestartReceipt {
        fence: lease.op_fence,
        effect_key: "effect",
        agent_id: "agent",
        conversation_id: "retained",
    };
    assert!(owner_restart_guard(
        state(),
        &lease,
        response(),
        "effect",
        at
    ));
    assert!(!owner_restart_guard(
        state(),
        &other,
        response(),
        "effect",
        at
    ));
    assert!(!owner_restart_guard(
        state(),
        &lease,
        response(),
        "other",
        at
    ));
    assert!(!owner_restart_guard(
        state(),
        &lease,
        response(),
        "effect",
        "2026-01-02T03:04:04Z"
    ));
    let mut wrong = response();
    wrong.conversation_id = "other";
    assert!(!owner_restart_guard(state(), &lease, wrong, "effect", at));
    let mut absent = state();
    absent.conversation_id = None;
    assert!(!owner_restart_guard(
        absent,
        &lease,
        response(),
        "effect",
        at
    ));
    let mut stale = state();
    stale.stop_requested = true;
    assert!(!owner_restart_guard(
        stale,
        &lease,
        response(),
        "effect",
        at
    ));
    let mut stale = state();
    stale.runtime_generation = Some(0);
    assert!(!owner_restart_guard(
        stale,
        &lease,
        response(),
        "effect",
        at
    ));
}
