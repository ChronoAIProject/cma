use super::*;
use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::lifecycle_test_support::{agent, sandbox, NOW};
use crate::sandbox::{AgentStopReason, AgentWorkLease};

#[test]
fn native_retirement_settles_only_numbered_stopping_custody() {
    let at_ms = i64::try_from(seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let mut parent = sandbox();
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.runtime_id = "agent-sandbox:fixture:runtime".into();
    runtime.boot_id = Some("a".repeat(32));
    runtime.provision_generation = Some(1);
    parent.lifecycle.runtime_generation_high_water = 1;
    let retire = ActiveOpLease::successor(
        None,
        "fixture-retire".into(),
        MajorOpKind::RetireSandbox,
        "reconciler".into(),
        at_ms,
    )
    .unwrap();
    parent.begin_retirement(NOW.into(), retire).unwrap();

    let mut stopping = agent("agt_stopping", "fixture-conversation", 5);
    stopping.status = AgentStatus::Working;
    stopping.conversation.active_turn = Some(5);
    stopping
        .request_stop(AgentStopReason::Owner, NOW.into())
        .unwrap();
    let stop = ActiveOpLease::successor(
        None,
        "fixture-stop".into(),
        MajorOpKind::StopAgent,
        "worker".into(),
        at_ms,
    )
    .unwrap();
    stopping.hydrate_operation_lease(Some(stop.clone()));

    let mut request = SandboxRuntimeLossRequest {
        sandbox_id: parent.id.clone(),
        expected_revision: parent.revision,
        expected_runtime: parent.runtime.clone(),
        retain_runtime: false,
        native_retirement_finality: true,
        interruption_cause: Default::default(),
        observed_at: NOW.into(),
    };
    let apply = |child: &Agent, request: &SandboxRuntimeLossRequest| {
        apply_sandbox_runtime_loss(
            &parent,
            &[(child.clone(), child.conversation.last_seq)],
            request,
        )
        .unwrap()
    };
    let SandboxRuntimeLossApplication::Persist(mutation) = apply(&stopping, &request) else {
        panic!("proved native retirement must settle the admitted Stop");
    };
    let [settled] = mutation.agents.as_slice() else {
        panic!("the numbered Stopping Agent must be included");
    };
    assert_eq!(settled.expected_revision, stopping.revision);
    assert_eq!(settled.expected_last_seq, stopping.conversation.last_seq);
    assert_eq!(settled.agent.status, AgentStatus::Stopped);
    assert_eq!(settled.agent.stop_reason, Some(AgentStopReason::Owner));
    assert!(settled.agent.operation_lease().is_none());
    assert!(settled.agent.conversation.active_turn.is_none());
    assert_eq!(
        settled
            .logs
            .iter()
            .filter(|log| matches!(log, AgentLogKind::TurnInterrupted { turn_sequence: 5 }))
            .count(),
        1
    );

    let mut ordinary = stopping.clone();
    ordinary.work.lease = Some(AgentWorkLease {
        holder: "ordinary-worker".into(),
        fence: 1,
        expires_at: NOW.into(),
    });
    let mut wrong_operation = stopping.clone();
    let mut wrong_lease = stop.clone();
    wrong_lease.op_kind = MajorOpKind::RestartAgent;
    wrong_operation.hydrate_operation_lease(Some(wrong_lease));
    let mut absent = stopping.clone();
    absent.hydrate_operation_lease(None);
    for child in [&ordinary, &wrong_operation, &absent] {
        assert_eq!(
            apply(child, &request),
            SandboxRuntimeLossApplication::Complete(SandboxRuntimeLossOutcome::NotEligible)
        );
    }

    request.native_retirement_finality = false;
    let SandboxRuntimeLossApplication::Persist(unproved) = apply(&stopping, &request) else {
        panic!("ordinary recovery keeps its existing treatment of Stopping");
    };
    assert!(unproved.agents.is_empty());
}
