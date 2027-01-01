//! Boundary tests for the restart by the owner and for the work that discovery offers.
use std::collections::BTreeSet;

use cma_sandbox_domain::agent::discovery::{
    holdable_startup, pending_operation, pending_tasks, startup_included, PendingTasks,
    StartingAgent, StartupScope, WaitingAgent,
};
use cma_sandbox_domain::agent::restart::{
    next_sequence, open_message_turn, owner_restart, require_closed_turn, require_open_turn,
    RestartPlan, StoppedAgent,
};
use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_log_records::AgentLogKind;
use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::agent_work::AgentWorkState;
use cma_sandbox_domain::first_message::FirstMessageRecord;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as First;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::profiles::{AgentProfileContent, PermissionLevel, ThinkingEffort};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::agent_work_discovery::{PendingAgentWork, StartupWorkFilter};
use cma_sandbox_domain::store::{AgentConnectionRecoveryCandidate, AgentStopReason};
use cma_sandbox_domain::worktree::Worktree;
use cma_sandbox_domain::SandboxModelError;
use cma_types::SandboxId;
use serde_json::json;

const NOW: &str = "2026-01-02T03:04:05Z";
const LATER: &str = "2026-01-02T03:04:06Z";

const STATUSES: [AgentStatus; 11] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];

const FIRST: [First; 7] = [
    First::Queued,
    First::DispatchFenced,
    First::WriteConfirmed,
    First::ExecutionObserved,
    First::Completed,
    First::Failed,
    First::RecoveryRequired,
];

fn agent(status: &str) -> Agent {
    let mut agent = json!({
        "id": "agent", "worktree_id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox",
        "owner": "owner", "creation_key": "creation-1", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": AgentProfileContent {
                isolated_agent: false, model: Some("model-a".into()), thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded, skills: vec![], system_prompt: String::new(),
            },
        },
        "status": status,
        "conversation": {"last_seq": 9, "conversation_id": "conversation", "runtime_generation": 1},
        "work": AgentWorkState::settled(NOW.into()),
        "created_at": NOW, "updated_at": NOW, "ready_at": NOW, "origin": {"type": "manual"}, "revision": 3,
    });
    if status == "stopped" {
        agent["stopped_at"] = json!(NOW);
        agent["stop_reason"] = json!("owner");
    }
    serde_json::from_value(agent).unwrap()
}

fn worktree() -> Worktree {
    serde_json::from_value(json!({
        "id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox", "owner": "owner",
        "name": "main", "path": "/home/cma/worktrees/main", "branch": "main",
        "base_commit": "b".repeat(40), "status": "ready", "agent_id": "agent", "revision": 1,
    }))
    .unwrap()
}

fn lease(kind: &str, fence: u64, owner: &str, phase: &str) -> ActiveOpLease {
    serde_json::from_value(json!({
        "op_id": "operation", "op_kind": kind, "op_fence": fence, "owner_member": owner,
        "lease_until_ms": 1, "deadline_at_ms": 2, "phase": phase,
    }))
    .unwrap()
}

/// The first message of the Agent, sent as turn 5.
fn sent_message() -> FirstMessageRecord {
    let mut first = FirstMessageRecord::new("creation-1", "hello", NOW).unwrap();
    first.fence_dispatch_for(5, 1, 1, NOW.into()).unwrap();
    first
}

fn stopped<'a>() -> StoppedAgent<'a> {
    StoppedAgent {
        status: AgentStatus::Stopped,
        stop: Some(&AgentStopReason::Owner),
        requested_stop: None,
        stopped_at: Some(10),
        updated_at: Some(10),
        was_ready: true,
        deleted: false,
        failed: false,
        queued: 0,
        first_message: None,
        operation: None,
        settled: true,
        active_turn: None,
        revision: 3,
        last_sequence: 9,
    }
}

#[test]
fn only_a_settled_owner_stop_restarts() {
    let admitted = |agent| owner_restart(agent, Some(10));
    let plan = |last_sequence, interrupted| {
        Some(RestartPlan {
            revision: 4,
            last_sequence,
            interrupted,
        })
    };
    assert_eq!(admitted(stopped()), plan(9, false));
    let left_open = StoppedAgent {
        active_turn: Some(5),
        ..stopped()
    };
    assert_eq!(admitted(left_open), plan(10, true));
    for status in STATUSES {
        let wanted = (status == AgentStatus::Stopped)
            .then_some(plan(9, false))
            .flatten();
        assert_eq!(
            admitted(StoppedAgent {
                status,
                ..stopped()
            }),
            wanted,
            "{status:?}"
        );
    }
    for state in FIRST {
        let ended = matches!(state, First::Completed | First::Failed);
        let agent = StoppedAgent {
            first_message: Some(state),
            ..stopped()
        };
        assert_eq!(admitted(agent).is_some(), ended, "{state:?}");
    }
    use AgentOperationDelivery as Operation;
    for (state, held) in [
        (Operation::DispatchFenced, true),
        (Operation::WriteConfirmed, false),
        (Operation::ExecutionObserved, false),
        (Operation::PreWriteFailed, false),
        (Operation::RecoveryRequired, true),
        (Operation::RuntimeLost, false),
    ] {
        let agent = StoppedAgent {
            operation: Some(state),
            ..stopped()
        };
        assert_eq!(admitted(agent).is_none(), held, "{state:?}");
    }
    let operator = AgentStopReason::Operator;
    for (what, refused) in [
        (
            "no stop",
            StoppedAgent {
                stop: None,
                ..stopped()
            },
        ),
        (
            "other stop",
            StoppedAgent {
                stop: Some(&operator),
                ..stopped()
            },
        ),
        (
            "new stop",
            StoppedAgent {
                requested_stop: Some(&operator),
                ..stopped()
            },
        ),
        (
            "no stop time",
            StoppedAgent {
                stopped_at: None,
                ..stopped()
            },
        ),
        (
            "late stop",
            StoppedAgent {
                stopped_at: Some(11),
                ..stopped()
            },
        ),
        (
            "no change time",
            StoppedAgent {
                updated_at: None,
                ..stopped()
            },
        ),
        (
            "late change",
            StoppedAgent {
                updated_at: Some(11),
                ..stopped()
            },
        ),
        (
            "never ready",
            StoppedAgent {
                was_ready: false,
                ..stopped()
            },
        ),
        (
            "deleted",
            StoppedAgent {
                deleted: true,
                ..stopped()
            },
        ),
        (
            "failed",
            StoppedAgent {
                failed: true,
                ..stopped()
            },
        ),
        (
            "queued",
            StoppedAgent {
                queued: 1,
                ..stopped()
            },
        ),
        (
            "open work",
            StoppedAgent {
                settled: false,
                ..stopped()
            },
        ),
        (
            "last revision",
            StoppedAgent {
                revision: u64::MAX,
                ..stopped()
            },
        ),
        (
            "full log",
            StoppedAgent {
                last_sequence: u64::MAX,
                ..left_open
            },
        ),
    ] {
        assert_eq!(admitted(refused), None, "{what}");
    }
    assert_eq!(owner_restart(stopped(), None), None);
    assert_eq!(owner_restart(stopped(), Some(9)), None);
    // A full log is no obstacle while no turn is open.
    let full = StoppedAgent {
        last_sequence: u64::MAX,
        ..stopped()
    };
    assert_eq!(admitted(full), plan(u64::MAX, false));
}

#[test]
fn an_admitted_restart_changes_only_its_own_fields() {
    let before = agent("stopped");
    let after = before
        .admit_owner_restart(&worktree(), LATER.into())
        .unwrap();
    let mut expected = before.clone();
    expected.status = AgentStatus::Restarting;
    expected.revision = 4;
    expected.stop_reason = None;
    expected.stopped_at = None;
    expected.updated_at = LATER.into();
    assert_eq!(json!(after), json!(expected));
    assert_eq!(
        before
            .admit_owner_restart(&worktree(), "yesterday".into())
            .unwrap_err(),
        SandboxModelError::invalid_value("agent.restart")
    );
    assert!(before
        .validate_owner_restart_preflight(&worktree(), LATER.into())
        .is_ok());
}

#[test]
fn an_owner_stop_settles_the_first_message_before_the_restart() {
    let mut before = agent("stopped");
    before.conversation.first_message = Some(sent_message());
    assert_eq!(before.owner_restart_first_message_turn(), Some(5));
    // Alone, the open first message refuses the restart.
    assert!(before
        .plan_owner_restart(&worktree(), LATER.into())
        .is_err());
    assert!(before
        .validate_owner_restart_preflight(&worktree(), LATER.into())
        .is_ok());
    let (after, logs) = before
        .plan_owner_restart_after_interruption(&worktree(), LATER.into(), 5)
        .unwrap();
    assert_eq!(after.conversation.last_seq, 10);
    assert!(after.conversation.first_message.unwrap().is_terminal());
    assert!(
        matches!(
            logs.as_slice(),
            [AgentLogKind::FirstMessageChanged {
                state: First::Failed,
                ..
            }]
        ),
        "{logs:?}"
    );
    assert_eq!(
        before
            .plan_owner_restart_after_interruption(&worktree(), LATER.into(), 4)
            .unwrap_err(),
        SandboxModelError::invalid_value("agent.restart.first_message")
    );
}

#[test]
fn a_full_log_takes_no_more_rows() {
    assert_eq!(next_sequence(0), Some(1));
    assert_eq!(next_sequence(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_sequence(u64::MAX), None);
}

#[test]
fn an_owner_stop_leaves_the_open_first_message() {
    let owner = AgentStopReason::Owner;
    let open = |state, turn, last, active| {
        open_message_turn(
            AgentStatus::Stopped,
            Some(&owner),
            state,
            turn,
            last,
            active,
        )
    };
    for state in FIRST {
        let ended = matches!(state, First::Completed | First::Failed);
        let wanted = (!ended).then_some(5);
        assert_eq!(open(Some(state), Some(5), 5, None), wanted, "{state:?}");
        assert_eq!(open(Some(state), Some(5), 9, Some(5)), wanted, "{state:?}");
    }
    let sent = Some(First::WriteConfirmed);
    assert_eq!(open(None, Some(5), 9, None), None);
    assert_eq!(open(sent, None, 9, None), None);
    assert_eq!(open(sent, Some(0), 9, None), None);
    assert_eq!(open(sent, Some(5), 4, None), None);
    assert_eq!(open(sent, Some(5), 9, Some(6)), None);
    for status in STATUSES {
        let turn = open_message_turn(status, Some(&owner), sent, Some(5), 9, None);
        assert_eq!(turn.is_some(), status == AgentStatus::Stopped, "{status:?}");
    }
    for stop in [None, Some(&AgentStopReason::Operator)] {
        assert_eq!(
            open_message_turn(AgentStatus::Stopped, stop, sent, Some(5), 9, None),
            None
        );
    }
}

#[test]
fn a_direct_restart_needs_a_closed_turn() {
    let refusal = SandboxModelError::invalid_value("agent.restart");
    assert_eq!(require_closed_turn(None), Ok(()));
    assert_eq!(require_closed_turn(Some(0)), Err(refusal.clone()));
    let mut open = agent("stopped");
    open.conversation.active_turn = Some(5);
    assert_eq!(
        open.admit_owner_restart(&worktree(), LATER.into())
            .unwrap_err(),
        refusal
    );
}

#[test]
fn an_interruption_names_the_open_turn() {
    let refusal = SandboxModelError::invalid_value("agent.restart.first_message");
    assert_eq!(require_open_turn(Some(5), 5), Ok(()));
    assert_eq!(require_open_turn(Some(5), 6), Err(refusal.clone()));
    assert_eq!(require_open_turn(None, 5), Err(refusal));
}

#[test]
fn only_an_unclaimed_startup_can_wait() {
    let free = lease("start_agent", 4, "unclaimed", "executing");
    let waits = StartingAgent {
        status: AgentStatus::Starting,
        stop: None,
        lease: Some(&free),
        fence: 4,
        work_leased: false,
        cleanup_debts: 0,
    };
    for status in STATUSES {
        let held = holdable_startup(StartingAgent { status, ..waits });
        assert_eq!(held, status == AgentStatus::Starting, "{status:?}");
    }
    for other in [
        lease("turn", 4, "unclaimed", "executing"),
        lease("start_agent", 5, "unclaimed", "executing"),
        lease("start_agent", 4, "member", "executing"),
        lease("start_agent", 4, "", "executing"),
        lease("start_agent", 4, "unclaimed", "fencing_rollback"),
    ] {
        assert!(
            !holdable_startup(StartingAgent {
                lease: Some(&other),
                ..waits
            }),
            "{other:?}"
        );
    }
    for changed in [
        StartingAgent {
            lease: None,
            ..waits
        },
        StartingAgent {
            stop: Some(&AgentStopReason::Owner),
            ..waits
        },
        StartingAgent {
            work_leased: true,
            ..waits
        },
        StartingAgent {
            cleanup_debts: 1,
            ..waits
        },
    ] {
        assert!(!holdable_startup(changed));
    }
}

#[test]
fn a_filter_hides_only_a_startup_that_can_wait() {
    let mut waiting = agent("starting");
    waiting.hydrate_operation_lease(Some(lease("start_agent", 4, "unclaimed", "executing")));
    assert!(StartupWorkFilter::can_hold(&waiting));
    let mut claimed = waiting.clone();
    claimed.hydrate_operation_lease(Some(lease("start_agent", 4, "member", "executing")));
    let (own, foreign) = (SandboxId("sandbox".into()), SandboxId("other".into()));
    let listed = BTreeSet::from([own.clone(), foreign.clone()]);
    let unlisted = BTreeSet::from([foreign.clone()]);
    for (filter, waits, runs) in [
        (StartupWorkFilter::All, true, true),
        (StartupWorkFilter::Exclude(&listed), false, true),
        (StartupWorkFilter::Exclude(&unlisted), true, true),
        (StartupWorkFilter::Probe(&own), true, false),
        (StartupWorkFilter::Probe(&foreign), false, false),
    ] {
        assert_eq!(
            (filter.includes(&waiting), filter.includes(&claimed)),
            (waits, runs)
        );
    }
    let parts = StartingAgent {
        status: AgentStatus::Ready,
        stop: None,
        lease: None,
        fence: 0,
        work_leased: false,
        cleanup_debts: 0,
    };
    assert!(startup_included(StartupScope::Exclude(true), parts));
}

#[test]
fn each_control_status_waits_for_its_operation() {
    let owner = AgentStopReason::Owner;
    for status in STATUSES {
        let (free, asked) = match status {
            AgentStatus::Starting => (Some(MajorOpKind::StartAgent), None),
            AgentStatus::Stopping => (Some(MajorOpKind::StopAgent), Some(MajorOpKind::StopAgent)),
            AgentStatus::Restarting => (
                Some(MajorOpKind::RestartAgent),
                Some(MajorOpKind::RestartAgent),
            ),
            AgentStatus::Deleting => (
                Some(MajorOpKind::DeleteAgent),
                Some(MajorOpKind::DeleteAgent),
            ),
            _ => (None, None),
        };
        assert_eq!(pending_operation(status, None), free, "{status:?}");
        assert_eq!(pending_operation(status, Some(&owner)), asked, "{status:?}");
    }
}

#[test]
fn an_agent_is_pending_for_its_own_tasks() {
    let stop = lease("stop_agent", 8, "member", "executing");
    let start = lease("start_agent", 8, "member", "executing");
    let agent_waits = WaitingAgent {
        status: AgentStatus::Stopping,
        stop: None,
        lease: Some(&stop),
        fence: 8,
        skill_admitted: true,
        first_message: Some(First::Queued),
    };
    let tasks = |operation, skill, first_message, controlled| {
        Some(PendingTasks {
            operation,
            skill,
            first_message,
            controlled,
        })
    };
    assert_eq!(pending_tasks(agent_waits), tasks(true, false, false, true));
    assert_eq!(
        pending_tasks(WaitingAgent {
            fence: 9,
            ..agent_waits
        }),
        None
    );
    assert_eq!(
        pending_tasks(WaitingAgent {
            lease: Some(&start),
            ..agent_waits
        }),
        None
    );
    assert_eq!(
        pending_tasks(WaitingAgent {
            lease: None,
            ..agent_waits
        }),
        None
    );
    let ready = WaitingAgent {
        status: AgentStatus::Ready,
        ..agent_waits
    };
    assert_eq!(pending_tasks(ready), tasks(false, true, true, false));
    let quiet = WaitingAgent {
        skill_admitted: false,
        first_message: Some(First::Completed),
        ..ready
    };
    assert_eq!(pending_tasks(quiet), None);
    let asked = WaitingAgent {
        stop: Some(&AgentStopReason::Owner),
        ..ready
    };
    assert_eq!(pending_tasks(asked), None);
    let starting = WaitingAgent {
        status: AgentStatus::Starting,
        ..agent_waits
    };
    assert_eq!(pending_tasks(starting), tasks(false, false, false, true));

    let mut record = agent("stopping");
    record.hydrate_operation_lease(Some(stop.clone()));
    let pending = PendingAgentWork::from_agent(&record).unwrap();
    assert_eq!(
        pending.operation,
        Some((stop.op_kind, stop.op_id, 8, stop.phase))
    );
    assert_eq!(
        (
            pending.skill,
            pending.first_message,
            pending.control_revision
        ),
        (None, None, Some(3))
    );
    let mut record = agent("ready");
    assert!(PendingAgentWork::from_agent(&record).is_none());
    record.conversation.first_message = Some(sent_message());
    let pending = PendingAgentWork::from_agent(&record).unwrap();
    assert_eq!(pending.first_message, Some(("creation-1".into(), 1, 0, 1)));
    assert_eq!((pending.operation, pending.control_revision), (None, None));
}

#[test]
fn a_live_agent_keeps_its_connection() {
    let read = |agent: &Agent| AgentConnectionRecoveryCandidate::from_agent(agent);
    let ready = agent("ready");
    let found = read(&ready).unwrap();
    assert_eq!(
        (found.conversation_id.as_str(), found.runtime_generation),
        ("conversation", 1)
    );
    assert_eq!(
        (
            found.recovery_eligible,
            found.active_work,
            found.managed_context_eligible
        ),
        (true, false, true)
    );
    for status in STATUSES {
        let mut changed = ready.clone();
        changed.status = status;
        let found = read(&changed);
        assert_eq!(found.is_some(), status.is_live(), "{status:?}");
        if let Some(found) = found {
            let quiet = status == AgentStatus::Ready;
            assert_eq!(
                (found.active_work, found.managed_context_eligible),
                (!quiet, quiet),
                "{status:?}"
            );
        }
    }
    let mut busy = ready.clone();
    busy.conversation.first_message = Some(sent_message());
    let found = read(&busy).unwrap();
    assert_eq!(
        (
            found.recovery_eligible,
            found.active_work,
            found.managed_context_eligible
        ),
        (true, true, false)
    );
    for change in [
        json!({"conversation_id": null}),
        json!({"runtime_generation": 0}),
        json!({"conversation_id": ""}),
    ] {
        let mut record = json!(ready);
        for (key, value) in change.as_object().unwrap() {
            record["conversation"][key] = value.clone();
        }
        let changed: Agent = serde_json::from_value::<Agent>(record).unwrap();
        assert!(read(&changed).is_none(), "{change}");
    }
    // Invalid settings stop the managed context, not the connection.
    let mut unnamed = ready.clone();
    unnamed.profile.content.model = None;
    let found = read(&unnamed).unwrap();
    assert!(!found.managed_context_eligible && found.recovery_eligible);
    for (length, valid) in [(32 * 1024, true), (32 * 1024 + 1, false)] {
        let mut saved = ready.clone();
        let mut settings = ready.settings();
        settings.system_prompt = Some("x".repeat(length));
        saved.conversation.settings = Some(settings);
        let found = read(&saved).unwrap();
        assert_eq!(found.managed_context_eligible, valid, "{length}");
        assert!(found.recovery_eligible);
    }
}
