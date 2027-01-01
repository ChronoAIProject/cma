//! Boundary tests for the Stop that an owner requests.
use cma_sandbox_domain::agent::owner_stop::{interrupted_message, stopped_turn};
use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_log_records::AgentLogKind;
use cma_sandbox_domain::agent_work::AgentWorkState;
use cma_sandbox_domain::first_message::FirstMessageRecord;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as First;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind as Kind};
use cma_sandbox_domain::profiles::{AgentProfileContent, PermissionLevel, ThinkingEffort};
use cma_sandbox_domain::status::AgentStatus as Status;
use cma_sandbox_domain::store::AgentStopReason as Reason;
use serde_json::json;

const NOW: &str = "2026-01-02T03:04:05Z";
const LATER: &str = "2026-01-02T03:04:06Z";

const STATUSES: [Status; 11] = [
    Status::Starting,
    Status::Ready,
    Status::Working,
    Status::WaitingApproval,
    Status::Paused,
    Status::Stopping,
    Status::Stopped,
    Status::Restarting,
    Status::Deleting,
    Status::Failed,
    Status::Deleted,
];

const REASONS: [Reason; 6] = [
    Reason::Owner,
    Reason::Operator,
    Reason::RuntimeLost,
    Reason::SandboxRetired,
    Reason::BindingRetired,
    Reason::Failed,
];

const KINDS: [Kind; 13] = [
    Kind::ClaimPreparedSandbox,
    Kind::ProvisionSandbox,
    Kind::CreateWorkspace,
    Kind::RemoveWorkspace,
    Kind::StartAgent,
    Kind::Turn,
    Kind::StopAgent,
    Kind::RestartAgent,
    Kind::DeleteAgent,
    Kind::PauseSandbox,
    Kind::ReviveSandbox,
    Kind::UpdateSandboxImage,
    Kind::RetireSandbox,
];

/// A working Agent in turn 5 whose owner asked for a Stop, with the lease of the given operation.
fn stopping(kind: &str) -> Agent {
    let mut agent: Agent = serde_json::from_value(json!({
        "id": "agent", "worktree_id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox",
        "owner": "owner", "creation_key": "creation-1", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": AgentProfileContent {
                isolated_agent: false, model: Some("model-a".into()), thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded, skills: vec![], system_prompt: String::new(),
            },
        },
        "status": "stopping", "requested_stop_reason": "owner",
        "conversation": {
            "last_seq": 9, "conversation_id": "conversation", "runtime_generation": 1, "active_turn": 5,
        },
        "work": AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "ready_at": NOW, "origin": {"type": "manual"}, "revision": 3,
    }))
    .unwrap();
    let lease: ActiveOpLease = serde_json::from_value(json!({
        "op_id": "operation", "op_kind": kind, "op_fence": 1, "owner_member": "member",
        "lease_until_ms": 1, "deadline_at_ms": 2, "phase": "executing",
    }))
    .unwrap();
    agent.work.hydrate_operation_lease(Some(lease));
    agent
}

fn message(turn: u64) -> FirstMessageRecord {
    let mut first = FirstMessageRecord::new("creation-1", "hello", NOW).unwrap();
    first.fence_dispatch_for(turn, 1, 1, NOW.into()).unwrap();
    first
}

#[test]
fn only_the_stop_of_the_owner_ends_the_turn() {
    for status in STATUSES {
        for reason in REASONS.iter().map(Some).chain([None]) {
            for kind in KINDS.into_iter().map(Some).chain([None]) {
                let settles = status == Status::Stopping
                    && reason == Some(&Reason::Owner)
                    && kind == Some(Kind::StopAgent);
                let ended = stopped_turn(status, reason, kind, Some(5));
                assert_eq!(
                    ended,
                    settles.then_some(5),
                    "{status:?} {reason:?} {kind:?}"
                );
                assert_eq!(stopped_turn(status, reason, kind, None), None);
            }
        }
    }
}

#[test]
fn only_the_open_message_of_the_ended_turn_is_settled() {
    let open = [
        First::Queued,
        First::DispatchFenced,
        First::WriteConfirmed,
        First::ExecutionObserved,
        First::RecoveryRequired,
    ];
    for state in open {
        assert!(interrupted_message(state, Some(5), Some(5)), "{state:?}");
    }
    for state in open.into_iter().chain([First::Completed, First::Failed]) {
        for (turn, ended) in [
            (Some(5), Some(6)),
            (Some(5), None),
            (None, Some(5)),
            (None, None),
        ] {
            assert!(
                !interrupted_message(state, turn, ended),
                "{state:?} {turn:?} {ended:?}"
            );
        }
    }
    assert!(!interrupted_message(First::Completed, Some(5), Some(5)));
    assert!(!interrupted_message(First::Failed, Some(5), Some(5)));
}

#[test]
fn an_owner_stop_reports_the_turn_and_then_its_message() {
    let mut agent = stopping("stop_agent");
    agent.conversation.first_message = Some(message(5));
    let logs = agent.settle_owner_stop(LATER).unwrap();
    assert!(
        matches!(
            logs.as_slice(),
            [
                AgentLogKind::TurnInterrupted { turn_sequence: 5 },
                AgentLogKind::FirstMessageChanged {
                    state: First::Failed,
                    ..
                }
            ]
        ),
        "{logs:?}"
    );
    assert_eq!(agent.conversation.active_turn, None);
    let first = agent.conversation.first_message.clone().unwrap();
    assert_eq!(first.state, First::Failed);
    assert_eq!(first.failed_at.as_deref(), Some(LATER));
    // A second settlement of the same Stop finds nothing.
    assert!(agent.settle_owner_stop(LATER).unwrap().is_empty());

    let mut other = stopping("stop_agent");
    other.conversation.first_message = Some(message(4));
    let logs = other.settle_owner_stop(LATER).unwrap();
    assert!(matches!(
        logs.as_slice(),
        [AgentLogKind::TurnInterrupted { turn_sequence: 5 }]
    ));
    assert_eq!(other.conversation.first_message, Some(message(4)));

    let mut deleting = stopping("delete_agent");
    deleting.conversation.first_message = Some(message(5));
    let before = deleting.clone();
    assert!(deleting.settle_owner_stop(LATER).unwrap().is_empty());
    assert_eq!(deleting, before);
}
