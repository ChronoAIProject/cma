use super::{finite_body, LaunchEventKind, LaunchEventView, TestLaunchStore};
use crate::rest::LaunchEventKindView;
use layer2_core::{
    sandbox::FirstMessageDelivery,
    trigger_domain::{
        LaunchBlockedReason, LaunchEffectKind, LaunchFailure, LaunchState, LaunchStep,
        LaunchStepKey, LaunchStepStatus, RepeatChoice, ServiceRequirementState,
    },
    AgentId, SandboxId, ServiceId, WorkspaceId,
};

// Each view variant has a distinct slot in the replay below. Adding a variant
// requires choosing a slot and supplying its independent wire example.
fn fixture_position(kind: &LaunchEventKindView) -> u64 {
    use LaunchEventKindView::*;
    match kind {
        Created => 1,
        ConfirmationRecorded => 2,
        StateChanged { .. } => 3,
        StepChanged { .. } => 4,
        SandboxResolved { .. } => 5,
        SandboxReplaced { .. } => 6,
        WorkspaceResolved { .. } => 7,
        WorkspaceReplaced { .. } => 8,
        AgentResolved { .. } => 9,
        RepeatChoiceRecorded { .. } => 10,
        RequirementChanged { .. } => 11,
        Blocked { .. } => 12,
        Resumed { .. } => 13,
        Deferred { .. } => 14,
        RetryScheduled { .. } => 15,
        EffectReconciled { .. } => 16,
        FirstMessageChanged { .. } => 17,
        Failed { .. } => 18,
        Cancelled => 19,
        Completed => 20,
    }
}

#[tokio::test]
async fn owner_replay_preserves_each_launch_tag_payload_and_event_id() {
    use LaunchEventKind::*;
    // The store replays independent examples in fixture order.
    let cases: [(LaunchEventKind, &str); 20] = [
        (Created, r#"{"type":"created"}"#),
        (ConfirmationRecorded, r#"{"type":"confirmation_recorded"}"#),
        (
            StateChanged {
                from: LaunchState::Resolving,
                to: LaunchState::SandboxPending,
            },
            r#"{"type":"state_changed","from":"resolving","to":"sandbox_pending"}"#,
        ),
        (
            StepChanged {
                step: LaunchStep {
                    key: LaunchStepKey::CheckingRequirements,
                    status: LaunchStepStatus::Completed,
                    safe_detail: "Checked".into(),
                    started_at: Some("2026-09-04T23:59:59Z".into()),
                    completed_at: Some("2026-09-05T00:00:00Z".into()),
                },
            },
            concat!(
                r#"{"type":"step_changed","step":{"key":"checking_requirements","status":"completed","safe_detail":"Checked","#,
                r#""started_at":"2026-09-04T23:59:59Z","completed_at":"2026-09-05T00:00:00Z"}}"#,
            ),
        ),
        (
            SandboxResolved {
                sandbox_id: SandboxId("sbx_one".into()),
                reused: true,
            },
            r#"{"type":"sandbox_resolved","sandbox_id":"sbx_one","reused":true}"#,
        ),
        (
            SandboxReplaced {
                previous_sandbox_id: SandboxId("sbx_one".into()),
                sandbox_id: SandboxId("sbx_two".into()),
            },
            r#"{"type":"sandbox_replaced","previous_sandbox_id":"sbx_one","sandbox_id":"sbx_two"}"#,
        ),
        (
            WorkspaceResolved {
                workspace_id: WorkspaceId("wks_one".into()),
                reused: false,
            },
            r#"{"type":"workspace_resolved","workspace_id":"wks_one","reused":false}"#,
        ),
        (
            WorkspaceReplaced {
                previous_workspace_id: WorkspaceId("wks_one".into()),
                workspace_id: WorkspaceId("wks_two".into()),
            },
            r#"{"type":"workspace_replaced","previous_workspace_id":"wks_one","workspace_id":"wks_two"}"#,
        ),
        (
            AgentResolved {
                agent_id: AgentId("agt_one".into()),
                reused: true,
            },
            r#"{"type":"agent_resolved","agent_id":"agt_one","reused":true}"#,
        ),
        (
            RepeatChoiceRecorded {
                choice: RepeatChoice::Resume,
            },
            r#"{"type":"repeat_choice_recorded","choice":"resume"}"#,
        ),
        (
            RequirementChanged {
                service: ServiceId::new("notes"),
                state: ServiceRequirementState::Missing,
            },
            r#"{"type":"requirement_changed","service":"notes","state":"missing"}"#,
        ),
        (
            Blocked {
                reason: LaunchBlockedReason::ConnectionRequired {
                    service: ServiceId::new("notes"),
                },
            },
            r#"{"type":"blocked","reason":{"type":"connection_required","service":"notes"}}"#,
        ),
        (
            Resumed {
                reason: LaunchBlockedReason::OrchestrationPaused,
            },
            r#"{"type":"resumed","reason":{"type":"orchestration_paused"}}"#,
        ),
        (
            Deferred {
                retry_at: "2026-09-05T00:01:00Z".into(),
            },
            r#"{"type":"deferred","retry_at":"2026-09-05T00:01:00Z"}"#,
        ),
        (
            RetryScheduled {
                attempt: 2,
                retry_at: "2026-09-05T00:02:00Z".into(),
            },
            r#"{"type":"retry_scheduled","attempt":2,"retry_at":"2026-09-05T00:02:00Z"}"#,
        ),
        (
            EffectReconciled {
                kind: LaunchEffectKind::CreateAgent,
                result_id: "agt_one".into(),
            },
            r#"{"type":"effect_reconciled","kind":"create_agent","result_id":"agt_one"}"#,
        ),
        (
            FirstMessageChanged {
                state: FirstMessageDelivery::ExecutionObserved,
            },
            r#"{"type":"first_message_changed","state":"execution_observed"}"#,
        ),
        (
            Failed {
                failure: LaunchFailure {
                    code: "busy".into(),
                    safe_detail: "Retry later".into(),
                    retryable: true,
                    occurred_at: "2026-09-05T00:00:00Z".into(),
                },
            },
            r#"{"type":"failed","failure":{"code":"busy","safe_detail":"Retry later","retryable":true,"occurred_at":"2026-09-05T00:00:00Z"}}"#,
        ),
        (Cancelled, r#"{"type":"cancelled"}"#),
        (Completed, r#"{"type":"completed"}"#),
    ];

    let store = TestLaunchStore::new(cases.iter().map(|(kind, _)| kind.clone()));
    let (status, bytes) =
        finite_body(&store, "/api/v1/agui/launches/lch_one/events?follow=false").await;
    assert_eq!(status, 200);
    let wire = std::str::from_utf8(&bytes).unwrap();
    let mut frames = wire.strip_suffix("\n\n").unwrap().split("\n\n");
    let events = store.events();
    assert_eq!(events.len(), cases.len());
    for (index, ((_, kind), event)) in cases.into_iter().zip(events).enumerate() {
        let seq = index as u64 + 1;
        let literal = format!(
            r#"{{"launch_id":"lch_one","seq":{seq},"appended_at":"2026-09-05T00:00:00Z","kind":{kind}}}"#
        );
        assert_eq!(
            frames.next().unwrap(),
            format!("id: {seq}\ndata: {literal}"),
            "event {seq}"
        );
        let decoded: LaunchEventView = serde_json::from_str(&literal).unwrap();
        assert_eq!(fixture_position(&decoded.kind), seq);
        assert_eq!(decoded, LaunchEventView::from(event));
    }
    assert_eq!(frames.next(), None);
}
