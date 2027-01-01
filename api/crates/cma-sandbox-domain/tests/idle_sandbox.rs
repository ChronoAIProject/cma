//! When a quiet Sandbox may be paused.
use cma_sandbox_domain::agent::Agent;
use cma_sandbox_domain::agent_log_records::{AgentLogEntry, AgentLogKind};
use cma_sandbox_domain::agent_work::{AgentWorkLease, AgentWorkState};
use cma_sandbox_domain::idle_evidence::children::{
    first_idle_refusal, idle_agent_refusal, idle_parent_refusal, idle_time_refusal,
    idle_workspace_refusal, IdleAgent, IdleParent, IdleWorkspace,
};
use cma_sandbox_domain::idle_evidence::{agentless_idle_refusal, agentless_idle_with_children};
use cma_sandbox_domain::inactivity::quiet::{
    agent_activity_refusal, live_work, platform_stop_admitted, quiet_pause_refusal,
    roster_activity_refusal, stored_refusal, timed_pause_refusal, usable_runtime, LiveWork,
    PauseSubject,
};
use cma_sandbox_domain::inactivity::refusal_form::refusal_form;
use cma_sandbox_domain::inactivity::{
    inactivity_pause_refusal, is_inactivity_pause_candidate, is_platform_stop_pause_candidate,
    is_quiet_pause_candidate, InactivityPauseRefusal as Refusal, SandboxAgentActivity,
    SandboxAgentLogActivity,
};
use cma_sandbox_domain::pause::QuietRefusal;
use cma_sandbox_domain::profiles::{
    AgentProfileContent, PermissionLevel, ThinkingEffort, WorkspaceLocation,
    WorkspaceProfileContent, WorkspaceProfileSnapshot,
};
use cma_sandbox_domain::queued_message::QueuedAgentMessage;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use cma_sandbox_domain::workspace::{Workspace, WorkspaceOrigin, WorkspaceSource};
use cma_sandbox_domain::workspace_work::{WorkspaceWorkLease, WorkspaceWorkState};
use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};
use serde_json::json;

mod sandbox_support;
use sandbox_support::{sandbox, CREATED, UPDATED};

/// 600 seconds after the last activity of the Sandbox.
const NOW: &str = "2026-01-02T03:14:05Z";
const UNREAD: &str = "yesterday";
const BOUNDS: (u64, u64) = (60, 3_600);
const LIVE: [AgentStatus; 5] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
];
const ENDED: [AgentStatus; 6] = [
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];

fn now() -> u64 {
    cma_types::seconds_from_rfc3339(NOW).unwrap()
}

fn activity(agent: &str) -> SandboxAgentActivity {
    SandboxAgentActivity {
        sandbox_id: SandboxId("sandbox-a".into()),
        agent_id: AgentId(agent.into()),
        status: AgentStatus::Ready,
        conversation_id: Some("conversation".into()),
        runtime_generation: Some(1),
        last_seq: 7,
        active_turn: None,
        work_pending: false,
        stop_requested: false,
        queued_messages_present: false,
        external_activity_present: false,
        open_terminal_or_desktop_session: false,
        newest_log: Some(SandboxAgentLogActivity {
            agent_id: AgentId(agent.into()),
            seq: 7,
            appended_at: UPDATED.into(),
            activity_at: None,
        }),
    }
}

fn agent(status: &str) -> Agent {
    let mut agent = json!({
        "id": "agent", "worktree_id": "worktree", "workspace_id": "workspace", "sandbox_id": "sandbox-a",
        "owner": "owner-a", "creation_key": "creation-1", "creation_fingerprint": "a".repeat(64),
        "profile": {
            "id": "profile", "revision": 1, "digest": "c".repeat(64),
            "content": AgentProfileContent {
                isolated_agent: false, model: Some("model-a".into()), thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded, skills: vec![], system_prompt: String::new(),
            },
        },
        "status": status,
        "conversation": {"last_seq": 7, "conversation_id": "conversation", "runtime_generation": 1},
        "work": AgentWorkState::settled(UPDATED.into()),
        "created_at": CREATED, "updated_at": UPDATED, "ready_at": CREATED, "origin": {"type": "manual"}, "revision": 3,
    });
    if status == "stopped" {
        agent["stopped_at"] = json!(UPDATED);
        agent["stop_reason"] = json!("owner");
    }
    serde_json::from_value(agent).unwrap()
}

fn agent_lease() -> AgentWorkLease {
    serde_json::from_value(json!({"holder": "worker", "fence": 1, "expires_at": NOW})).unwrap()
}

fn workspace() -> Workspace {
    Workspace {
        id: WorkspaceId("workspace".into()),
        sandbox_id: SandboxId("sandbox-a".into()),
        owner: SubjectId::new("owner-a"),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("profile".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(CREATED.into()),
        next_worktree_number: 1,
        created_at: CREATED.into(),
        ready_at: Some(UPDATED.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

#[test]
fn each_quiet_refusal_keeps_its_name() {
    for (refusal, stored, name) in [
        (
            QuietRefusal::SandboxNotActive,
            Refusal::SandboxNotActive,
            "sandbox_not_active",
        ),
        (
            QuietRefusal::InvalidRuntime,
            Refusal::InvalidRuntime,
            "invalid_runtime",
        ),
        (
            QuietRefusal::NoLiveAgents,
            Refusal::NoLiveAgents,
            "no_live_agents",
        ),
        (
            QuietRefusal::AgentNotQuiet,
            Refusal::AgentNotQuiet,
            "agent_not_quiet",
        ),
        (
            QuietRefusal::MissingConversation,
            Refusal::MissingConversation,
            "missing_conversation",
        ),
        (
            QuietRefusal::PendingAgentWork,
            Refusal::PendingAgentWork,
            "pending_agent_work",
        ),
        (
            QuietRefusal::PendingCommand,
            Refusal::PendingCommand,
            "pending_command",
        ),
        (
            QuietRefusal::OpenSession,
            Refusal::OpenSession,
            "open_session",
        ),
        (
            QuietRefusal::MissingLogEvidence,
            Refusal::MissingLogEvidence,
            "missing_log_evidence",
        ),
        (
            QuietRefusal::InvalidLogEvidence,
            Refusal::InvalidLogEvidence,
            "invalid_log_evidence",
        ),
        (
            QuietRefusal::RecentAgentActivity,
            Refusal::RecentAgentActivity,
            "recent_agent_activity",
        ),
        (
            QuietRefusal::InvalidActivityTime,
            Refusal::InvalidActivityTime,
            "invalid_activity_time",
        ),
        (
            QuietRefusal::PolicyChanged,
            Refusal::PolicyChanged,
            "policy_changed",
        ),
        (
            QuietRefusal::RecentSandboxActivity,
            Refusal::RecentSandboxActivity,
            "recent_sandbox_activity",
        ),
    ] {
        assert_eq!(stored_refusal(refusal), stored);
        assert_eq!(json!(stored), json!(name));
    }
}

#[test]
fn a_live_agent_reports_its_open_work() {
    let work = |status, settled, lease: bool, stop: bool, queued: &[u8]| {
        live_work(
            status,
            settled,
            lease.then_some(&1),
            stop.then_some(&1),
            queued,
        )
    };
    for status in LIVE {
        for (settled, lease, stop, queued) in [
            (true, false, false, &[][..]),
            (false, false, false, &[]),
            (true, true, false, &[]),
            (true, false, true, &[]),
            (true, false, false, &[1]),
        ] {
            assert_eq!(
                work(status, settled, lease, stop, queued),
                Some(LiveWork {
                    pending: !settled || lease,
                    stop_requested: stop,
                    queued: !queued.is_empty()
                })
            );
        }
    }
    for status in ENDED {
        assert_eq!(work(status, true, false, false, &[]), None);
    }

    let entry = AgentLogEntry {
        agent_id: AgentId("agent".into()),
        seq: 7,
        appended_at: UPDATED.into(),
        kind: AgentLogKind::TurnInterrupted { turn_sequence: 7 },
    };
    let read = |agent: &Agent| SandboxAgentActivity::from_live_agent(agent, Some(&entry));
    assert_eq!(read(&agent("ready")).unwrap(), activity("agent"));
    let unlogged = SandboxAgentActivity::from_live_agent(&agent("ready"), None).unwrap();
    assert_eq!(unlogged.newest_log, None);
    assert_eq!(
        read(&agent("stopped")).unwrap_err().to_string(),
        cma_sandbox_domain::SandboxModelError::invalid_value("sandbox.inactivity.live_agent")
            .to_string()
    );
    let mut busy = agent("ready");
    busy.work.lease = Some(agent_lease());
    busy.conversation.active_turn = Some(5);
    busy.conversation.queued_messages =
        vec![QueuedAgentMessage::new(2, "queued".into(), UPDATED.into()).unwrap()];
    let busy = read(&busy).unwrap();
    assert!(busy.work_pending && busy.queued_messages_present && !busy.stop_requested);
    assert_eq!(busy.active_turn, Some(5));
}

#[test]
fn a_usable_runtime_has_names_and_a_start() {
    let known = sandbox().runtime.unwrap();
    assert!(usable_runtime(Some(&known)));
    assert!(!usable_runtime(None));
    for blank in ["", " ", "\t\n", "\u{3000}"] {
        for field in 0..2 {
            let mut unnamed = known.clone();
            if field == 0 {
                unnamed.runtime_id = blank.into();
            } else {
                unnamed.runtime_version = blank.into();
            }
            assert!(!usable_runtime(Some(&unnamed)), "{field} {blank:?}");
        }
    }
    let mut undated = known;
    undated.bound_at = UNREAD.into();
    assert!(!usable_runtime(Some(&undated)));
}

#[test]
fn the_first_reason_of_an_agent_decides() {
    let quiet = activity("agent");
    assert_eq!(agent_activity_refusal(&quiet, now(), 599), None);
    assert_eq!(
        agent_activity_refusal(&quiet, now(), 600),
        Some(Refusal::RecentAgentActivity)
    );
    let mut paused = quiet.clone();
    paused.status = AgentStatus::Paused;
    assert_eq!(agent_activity_refusal(&paused, now(), 599), None);

    // Each change stands before the ones below it.
    let changes: [(fn(&mut SandboxAgentActivity), Refusal); 19] = [
        (|a| a.status = AgentStatus::Working, Refusal::AgentNotQuiet),
        (|a| a.conversation_id = None, Refusal::MissingConversation),
        (
            |a| a.conversation_id = Some(" ".into()),
            Refusal::MissingConversation,
        ),
        (
            |a| a.conversation_id = Some("c".repeat(513)),
            Refusal::MissingConversation,
        ),
        (
            |a| a.runtime_generation = None,
            Refusal::MissingConversation,
        ),
        (
            |a| a.runtime_generation = Some(0),
            Refusal::MissingConversation,
        ),
        (|a| a.last_seq = 0, Refusal::MissingConversation),
        (|a| a.active_turn = Some(1), Refusal::PendingAgentWork),
        (|a| a.work_pending = true, Refusal::PendingAgentWork),
        (|a| a.stop_requested = true, Refusal::PendingAgentWork),
        (
            |a| a.queued_messages_present = true,
            Refusal::PendingAgentWork,
        ),
        (
            |a| a.external_activity_present = true,
            Refusal::PendingCommand,
        ),
        (
            |a| a.open_terminal_or_desktop_session = true,
            Refusal::OpenSession,
        ),
        (|a| a.newest_log = None, Refusal::MissingLogEvidence),
        (
            |a| log(a).agent_id = AgentId("other".into()),
            Refusal::InvalidLogEvidence,
        ),
        (|a| log(a).seq = 6, Refusal::InvalidLogEvidence),
        (
            |a| log(a).appended_at = UNREAD.into(),
            Refusal::InvalidLogEvidence,
        ),
        (
            |a| log(a).activity_at = Some(UNREAD.into()),
            Refusal::InvalidLogEvidence,
        ),
        (
            |a| log(a).activity_at = Some(NOW.into()),
            Refusal::InvalidLogEvidence,
        ),
    ];
    for (place, (change, refusal)) in changes.iter().enumerate() {
        let mut changed = quiet.clone();
        change(&mut changed);
        assert_eq!(
            agent_activity_refusal(&changed, now(), 0),
            Some(*refusal),
            "{place}"
        );
        for (_, (later, last)) in changes.iter().enumerate().skip(place + 1) {
            if last != refusal && changed.newest_log.is_some() {
                let mut both = quiet.clone();
                later(&mut both);
                change(&mut both);
                assert_eq!(
                    agent_activity_refusal(&both, now(), 0),
                    Some(*refusal),
                    "{place}"
                );
            }
        }
    }
    // A proved quiet reconnection counts from the last real activity.
    let mut reconnected = quiet;
    log(&mut reconnected).activity_at = Some(CREATED.into());
    assert_eq!(agent_activity_refusal(&reconnected, now(), 844), None);
    assert_eq!(
        agent_activity_refusal(&reconnected, now(), 845),
        Some(Refusal::RecentAgentActivity)
    );
}

fn log(activity: &mut SandboxAgentActivity) -> &mut SandboxAgentLogActivity {
    activity.newest_log.as_mut().unwrap()
}

#[test]
fn a_list_names_each_own_agent_once() {
    let check =
        |rows: &[SandboxAgentActivity]| roster_activity_refusal("sandbox-a", rows, now(), 0);
    let (first, second, third) = (activity("a"), activity("b"), activity("c"));
    assert_eq!(check(&[]), None);
    assert_eq!(check(&[first.clone(), second.clone(), third.clone()]), None);
    for rows in [
        vec![first.clone(), first.clone()],
        vec![first.clone(), second.clone(), first.clone()],
        vec![first.clone(), second.clone(), third.clone(), second.clone()],
    ] {
        assert_eq!(check(&rows), Some(Refusal::InvalidAgentSet));
    }
    let mut foreign = third.clone();
    foreign.sandbox_id = SandboxId("sandbox-b".into());
    let mut busy = second.clone();
    busy.work_pending = true;
    assert_eq!(
        check(&[first.clone(), foreign.clone()]),
        Some(Refusal::InvalidAgentSet)
    );
    // The first row with a reason decides.
    assert_eq!(
        check(&[first.clone(), busy.clone(), foreign.clone()]),
        Some(Refusal::PendingAgentWork)
    );
    assert_eq!(
        check(&[foreign, busy.clone()]),
        Some(Refusal::InvalidAgentSet)
    );
    assert_eq!(
        check(&[first, third, busy]),
        Some(Refusal::PendingAgentWork)
    );
}

#[test]
fn a_quiet_pause_needs_a_running_sandbox() {
    let running = sandbox();
    let rows = [activity("a"), activity("b")];
    let subject = |status, known: bool| PauseSubject {
        sandbox: "sandbox-a",
        status,
        runtime: running.runtime.as_ref().filter(|_| known),
    };
    let check = |subject, rows: &[_]| quiet_pause_refusal(subject, rows, now(), 0);
    assert_eq!(check(subject(SandboxStatus::Active, true), &rows), None);
    assert_eq!(
        check(subject(SandboxStatus::Active, true), &[]),
        Some(Refusal::NoLiveAgents)
    );
    assert_eq!(
        check(subject(SandboxStatus::Active, false), &[]),
        Some(Refusal::InvalidRuntime)
    );
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        assert_eq!(
            check(subject(status, false), &[]),
            Some(Refusal::SandboxNotActive)
        );
        assert_eq!(
            check(subject(status, true), &rows),
            Some(Refusal::SandboxNotActive)
        );
    }
    assert!(is_quiet_pause_candidate(&running, &rows, NOW, 599));
    assert!(!is_quiet_pause_candidate(&running, &rows, NOW, 600));
    assert!(!is_quiet_pause_candidate(&running, &rows, UNREAD, 0));
    assert!(!is_quiet_pause_candidate(&running, &[], NOW, 0));
}

#[test]
fn an_inactivity_pause_needs_a_passed_threshold() {
    let running = sandbox();
    let rows = [activity("a")];
    let subject = PauseSubject {
        sandbox: "sandbox-a",
        status: SandboxStatus::Active,
        runtime: running.runtime.as_ref(),
    };
    for (last, at, seconds, expected) in [
        (UPDATED, NOW, 599, None),
        (UPDATED, NOW, 600, Some(Refusal::RecentSandboxActivity)),
        (UPDATED, NOW, 59, Some(Refusal::PolicyChanged)),
        (UPDATED, NOW, 60, None),
        (UPDATED, NOW, 3_601, Some(Refusal::PolicyChanged)),
        (UPDATED, NOW, 3_600, Some(Refusal::RecentSandboxActivity)),
        (UNREAD, NOW, 59, Some(Refusal::InvalidActivityTime)),
        (UPDATED, UNREAD, 59, Some(Refusal::InvalidActivityTime)),
        // The Sandbox was idle for longer than its Agent.
        (CREATED, NOW, 700, Some(Refusal::RecentAgentActivity)),
    ] {
        assert_eq!(
            timed_pause_refusal(subject, last, &rows, at, seconds, BOUNDS),
            expected
        );
        let mut stored = running.clone();
        stored.last_activity_at = last.into();
        assert_eq!(
            inactivity_pause_refusal(&stored, &rows, at, seconds, BOUNDS),
            expected
        );
        assert_eq!(
            is_inactivity_pause_candidate(&stored, &rows, at, seconds, BOUNDS),
            expected.is_none()
        );
    }
}

#[test]
fn a_spend_stop_pauses_an_empty_sandbox() {
    let running = sandbox();
    let mut busy = activity("b");
    busy.active_turn = Some(3);
    let mut recent = activity("c");
    log(&mut recent).appended_at = NOW.into();
    for (rows, admitted) in [
        (vec![], true),
        (vec![activity("a")], true),
        (vec![activity("a"), busy], false),
        (vec![activity("a"), activity("a")], false),
        (vec![recent], false),
    ] {
        assert_eq!(
            is_platform_stop_pause_candidate(&running, &rows, NOW),
            admitted
        );
        assert!(!is_platform_stop_pause_candidate(&running, &rows, UNREAD));
        let subject = PauseSubject {
            sandbox: "sandbox-a",
            status: SandboxStatus::Active,
            runtime: running.runtime.as_ref(),
        };
        assert_eq!(platform_stop_admitted(subject, &rows, NOW), admitted);
        let paused = PauseSubject {
            status: SandboxStatus::Paused,
            ..subject
        };
        assert!(!platform_stop_admitted(paused, &rows, NOW));
        let unbound = PauseSubject {
            runtime: None,
            ..subject
        };
        assert!(!platform_stop_admitted(unbound, &rows, NOW));
    }
}

#[test]
fn a_time_is_old_enough_or_refused() {
    let recent = Refusal::RecentAgentActivity;
    for (at, threshold, expected) in [
        (UPDATED, 599, None),
        (UPDATED, 600, Some(recent)),
        (NOW, 0, Some(recent)),
        (UPDATED, u64::MAX, Some(recent)),
        (UNREAD, 0, Some(Refusal::InvalidActivityTime)),
        ("", 0, Some(Refusal::InvalidActivityTime)),
    ] {
        assert_eq!(idle_time_refusal(at, now(), threshold, recent), expected);
    }
}

#[test]
fn the_sandbox_itself_is_checked_first() {
    let stored = sandbox();
    let parent = IdleParent {
        sandbox: "sandbox-a",
        owner: "owner-a",
        created_at: CREATED,
        last_activity_at: CREATED,
        runtime: stored.runtime.as_ref(),
    };
    let changes: [(IdleParent<'_>, Option<Refusal>); 6] = [
        (parent, None),
        (
            IdleParent {
                created_at: UNREAD,
                last_activity_at: NOW,
                ..parent
            },
            Some(Refusal::InvalidActivityTime),
        ),
        (
            IdleParent {
                created_at: NOW,
                last_activity_at: UNREAD,
                ..parent
            },
            Some(Refusal::RecentSandboxActivity),
        ),
        (
            IdleParent {
                last_activity_at: UNREAD,
                runtime: None,
                ..parent
            },
            Some(Refusal::InvalidActivityTime),
        ),
        (
            IdleParent {
                last_activity_at: NOW,
                runtime: None,
                ..parent
            },
            Some(Refusal::RecentSandboxActivity),
        ),
        (
            IdleParent {
                runtime: None,
                ..parent
            },
            Some(Refusal::InvalidRuntime),
        ),
    ];
    for (parent, expected) in changes {
        assert_eq!(idle_parent_refusal(parent, now(), 0), expected);
    }
    let mut runtime = stored.runtime.unwrap();
    for (bound, expected) in [
        (NOW, Refusal::RecentRuntimeActivity),
        (UNREAD, Refusal::InvalidActivityTime),
    ] {
        runtime.bound_at = bound.into();
        let parent = IdleParent {
            sandbox: "sandbox-a",
            owner: "owner-a",
            created_at: CREATED,
            last_activity_at: CREATED,
            runtime: Some(&runtime),
        };
        assert_eq!(idle_parent_refusal(parent, now(), 0), Some(expected));
    }
}

fn parent() -> IdleParent<'static> {
    IdleParent {
        sandbox: "sandbox-a",
        owner: "owner-a",
        created_at: CREATED,
        last_activity_at: CREATED,
        runtime: None,
    }
}

#[test]
fn a_retained_agent_is_finished_and_old() {
    let ended = IdleAgent {
        sandbox: "sandbox-a",
        owner: "owner-a",
        status: AgentStatus::Stopped,
        settled: true,
        lease: None,
        active_turn: None,
        queued: 0,
        updated_at: UPDATED,
    };
    let check = |agent| idle_agent_refusal::<u8>(parent(), &agent, now(), 599);
    for status in ENDED {
        assert_eq!(check(IdleAgent { status, ..ended }), None);
    }
    for status in LIVE {
        assert_eq!(
            check(IdleAgent { status, ..ended }),
            Some(Refusal::InvalidAgentSet)
        );
    }
    for agent in [
        IdleAgent {
            sandbox: "sandbox-b",
            settled: false,
            ..ended
        },
        IdleAgent {
            owner: "owner-b",
            settled: false,
            ..ended
        },
    ] {
        assert_eq!(check(agent), Some(Refusal::InvalidAgentSet));
    }
    for agent in [
        IdleAgent {
            settled: false,
            ..ended
        },
        IdleAgent {
            lease: Some(&1),
            ..ended
        },
        IdleAgent {
            active_turn: Some(1),
            ..ended
        },
        IdleAgent { queued: 1, ..ended },
    ] {
        assert_eq!(check(agent), Some(Refusal::PendingAgentWork));
        let unread = IdleAgent {
            updated_at: UNREAD,
            ..agent
        };
        assert_eq!(check(unread), Some(Refusal::PendingAgentWork));
    }
    let at = |updated_at| {
        check(IdleAgent {
            updated_at,
            ..ended
        })
    };
    assert_eq!(at(NOW), Some(Refusal::RecentAgentActivity));
    assert_eq!(at(UNREAD), Some(Refusal::InvalidActivityTime));
}

#[test]
fn a_retained_workspace_is_settled_and_old() {
    let ready = IdleWorkspace {
        sandbox: "sandbox-a",
        owner: "owner-a",
        status: WorkspaceStatus::Ready,
        settled: true,
        created_at: CREATED,
        ready_at: Some(UPDATED),
        removed_at: None,
    };
    let removed = IdleWorkspace {
        status: WorkspaceStatus::Removed,
        ready_at: None,
        removed_at: Some(UPDATED),
        ..ready
    };
    let check = |workspace| idle_workspace_refusal(parent(), &workspace, now(), 599);
    assert_eq!((check(ready), check(removed)), (None, None));
    for foreign in [
        IdleWorkspace {
            sandbox: "sandbox-b",
            settled: false,
            ..ready
        },
        IdleWorkspace {
            owner: "owner-b",
            settled: false,
            ..ready
        },
    ] {
        assert_eq!(check(foreign), Some(Refusal::InvalidStoredEvidence));
    }
    for status in [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
    ] {
        assert_eq!(
            check(IdleWorkspace { status, ..ready }),
            Some(Refusal::PendingWorkspaceWork)
        );
    }
    assert_eq!(
        check(IdleWorkspace {
            settled: false,
            ready_at: None,
            ..ready
        }),
        Some(Refusal::PendingWorkspaceWork)
    );
    for (workspace, expected) in [
        (
            IdleWorkspace {
                ready_at: None,
                removed_at: Some(UPDATED),
                created_at: NOW,
                ..ready
            },
            Refusal::InvalidActivityTime,
        ),
        (
            IdleWorkspace {
                removed_at: None,
                ready_at: Some(UPDATED),
                ..removed
            },
            Refusal::InvalidActivityTime,
        ),
        (
            IdleWorkspace {
                created_at: NOW,
                ready_at: Some(UNREAD),
                ..ready
            },
            Refusal::RecentWorkspaceActivity,
        ),
        (
            IdleWorkspace {
                created_at: UNREAD,
                ready_at: Some(NOW),
                ..ready
            },
            Refusal::InvalidActivityTime,
        ),
        (
            IdleWorkspace {
                ready_at: Some(NOW),
                ..ready
            },
            Refusal::RecentWorkspaceActivity,
        ),
    ] {
        assert_eq!(check(workspace), Some(expected));
    }
}

#[test]
fn the_first_child_with_a_reason_decides() {
    let stored = sandbox();
    let refusal = |agents: &[Agent], workspaces: &[Workspace], at: &str| {
        let refusal = agentless_idle_refusal(&stored, agents, workspaces, at, 599);
        assert_eq!(
            agentless_idle_with_children(&stored, agents, workspaces, at, 599),
            refusal.is_none()
        );
        refusal
    };
    let (ended, ready) = (agent("stopped"), workspace());
    assert_eq!(refusal(&[], &[], NOW), None);
    assert_eq!(
        refusal(
            &[ended.clone(), ended.clone()],
            &[ready.clone(), ready.clone()],
            NOW
        ),
        None
    );
    let mut leased = ended.clone();
    leased.work.lease = Some(agent_lease());
    let mut foreign = ended.clone();
    foreign.owner = SubjectId::new("owner-b");
    let mut held = ready.clone();
    held.work.lease = Some(WorkspaceWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: NOW.into(),
    });
    let mut recent = ready.clone();
    recent.ready_at = Some(NOW.into());
    for (agents, workspaces, expected) in [
        (
            vec![ended.clone(), leased.clone(), foreign.clone()],
            vec![held.clone()],
            Refusal::PendingAgentWork,
        ),
        (
            vec![ended.clone(), foreign, leased],
            vec![held.clone()],
            Refusal::InvalidAgentSet,
        ),
        (
            vec![ended.clone()],
            vec![ready.clone(), held.clone(), recent.clone()],
            Refusal::PendingWorkspaceWork,
        ),
        (
            vec![ended.clone()],
            vec![ready, recent, held],
            Refusal::RecentWorkspaceActivity,
        ),
    ] {
        assert_eq!(refusal(&agents, &workspaces, NOW), Some(expected));
        assert_eq!(
            refusal(&agents, &workspaces, UNREAD),
            Some(Refusal::InvalidActivityTime)
        );
        assert_eq!(
            refusal(&agents, &workspaces, UPDATED),
            Some(Refusal::RecentSandboxActivity)
        );
    }
    let quiet = IdleParent {
        runtime: stored.runtime.as_ref(),
        ..parent()
    };
    assert_eq!(first_idle_refusal::<u8>(quiet, &[], &[], NOW, 0), None);
}

/// The records as they were stored before their readers were written by hand.
mod before {
    use cma_types::{AgentId, SandboxId};

    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SandboxAgentLogActivity {
        agent_id: AgentId,
        seq: u64,
        appended_at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        activity_at: Option<String>,
    }

    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SandboxAgentActivity {
        sandbox_id: SandboxId,
        agent_id: AgentId,
        status: cma_sandbox_domain::status::AgentStatus,
        conversation_id: Option<String>,
        runtime_generation: Option<u64>,
        last_seq: u64,
        active_turn: Option<u64>,
        work_pending: bool,
        stop_requested: bool,
        queued_messages_present: bool,
        #[serde(default)]
        external_activity_present: bool,
        #[serde(default)]
        open_terminal_or_desktop_session: bool,
        newest_log: Option<SandboxAgentLogActivity>,
    }
}

#[test]
fn a_stored_activity_keeps_its_form() {
    let mut full = activity("agent");
    log(&mut full).activity_at = Some(CREATED.into());
    let mut inputs = vec![json!(null), json!([]), json!(["a", "b"]), json!("text")];
    for stored in [json!(full), json!(activity("agent"))] {
        inputs.push(stored.clone());
        for place in ["", "/newest_log"] {
            let names: Vec<_> = stored
                .pointer(place)
                .unwrap()
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect();
            for name in names.iter().map(String::as_str).chain(["other"]) {
                for value in [
                    None,
                    Some(json!(null)),
                    Some(json!(1)),
                    Some(json!("text")),
                    Some(json!([])),
                    Some(json!({})),
                ] {
                    let mut changed = stored.clone();
                    let fields = changed.pointer_mut(place).unwrap().as_object_mut().unwrap();
                    match value {
                        Some(value) => fields.insert(name.into(), value),
                        None => fields.remove(name),
                    };
                    inputs.push(changed);
                }
            }
        }
    }
    for input in inputs {
        let text = input.to_string();
        let now = serde_json::from_str::<SandboxAgentActivity>(&text);
        let before = serde_json::from_str::<before::SandboxAgentActivity>(&text);
        assert_eq!(
            now.map(|value| (format!("{value:?}"), json!(value).to_string()))
                .map_err(|error| error.to_string()),
            before
                .map(|value| (format!("{value:?}"), json!(value).to_string()))
                .map_err(|error| error.to_string()),
            "{text}"
        );
    }
}

/// The derived form that the stored refusals had before.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum StoredRefusal {
    AlwaysOn,
    PendingControl,
    LegacyLogAgentCount,
    LegacyLogExpectedRows,
    LegacyLogRetainedRows,
    LegacyLogBytes,
    LegacyLogProofPending,
    LegacyLogProofByteLimit,
    LegacyLogProofAggregateBytes,
    OpenSession,
    SessionEvidenceUnclear,
    PendingWorkspaceWork,
    SandboxNotActive,
    InvalidRuntime,
    InvalidActivityTime,
    RecentSandboxActivity,
    RecentRuntimeActivity,
    RecentWorkspaceActivity,
    NoLiveAgents,
    InvalidAgentSet,
    AgentNotQuiet,
    MissingConversation,
    PendingAgentWork,
    PendingCommand,
    MissingLogEvidence,
    InvalidLogEvidence,
    InvalidStoredEvidence,
    RecentAgentActivity,
    PendingLegacyReuse,
    PolicyChanged,
    PolicyGrace,
    SpendStopLifted,
    EvidenceUnavailable,
}

#[test]
fn each_refusal_keeps_its_stored_form() {
    let refusals = [
        (Refusal::AlwaysOn, StoredRefusal::AlwaysOn),
        (Refusal::PendingControl, StoredRefusal::PendingControl),
        (
            Refusal::LegacyLogAgentCount,
            StoredRefusal::LegacyLogAgentCount,
        ),
        (
            Refusal::LegacyLogExpectedRows,
            StoredRefusal::LegacyLogExpectedRows,
        ),
        (
            Refusal::LegacyLogRetainedRows,
            StoredRefusal::LegacyLogRetainedRows,
        ),
        (Refusal::LegacyLogBytes, StoredRefusal::LegacyLogBytes),
        (
            Refusal::LegacyLogProofPending,
            StoredRefusal::LegacyLogProofPending,
        ),
        (
            Refusal::LegacyLogProofByteLimit,
            StoredRefusal::LegacyLogProofByteLimit,
        ),
        (
            Refusal::LegacyLogProofAggregateBytes,
            StoredRefusal::LegacyLogProofAggregateBytes,
        ),
        (Refusal::OpenSession, StoredRefusal::OpenSession),
        (
            Refusal::SessionEvidenceUnclear,
            StoredRefusal::SessionEvidenceUnclear,
        ),
        (
            Refusal::PendingWorkspaceWork,
            StoredRefusal::PendingWorkspaceWork,
        ),
        (Refusal::SandboxNotActive, StoredRefusal::SandboxNotActive),
        (Refusal::InvalidRuntime, StoredRefusal::InvalidRuntime),
        (
            Refusal::InvalidActivityTime,
            StoredRefusal::InvalidActivityTime,
        ),
        (
            Refusal::RecentSandboxActivity,
            StoredRefusal::RecentSandboxActivity,
        ),
        (
            Refusal::RecentRuntimeActivity,
            StoredRefusal::RecentRuntimeActivity,
        ),
        (
            Refusal::RecentWorkspaceActivity,
            StoredRefusal::RecentWorkspaceActivity,
        ),
        (Refusal::NoLiveAgents, StoredRefusal::NoLiveAgents),
        (Refusal::InvalidAgentSet, StoredRefusal::InvalidAgentSet),
        (Refusal::AgentNotQuiet, StoredRefusal::AgentNotQuiet),
        (
            Refusal::MissingConversation,
            StoredRefusal::MissingConversation,
        ),
        (Refusal::PendingAgentWork, StoredRefusal::PendingAgentWork),
        (Refusal::PendingCommand, StoredRefusal::PendingCommand),
        (
            Refusal::MissingLogEvidence,
            StoredRefusal::MissingLogEvidence,
        ),
        (
            Refusal::InvalidLogEvidence,
            StoredRefusal::InvalidLogEvidence,
        ),
        (
            Refusal::InvalidStoredEvidence,
            StoredRefusal::InvalidStoredEvidence,
        ),
        (
            Refusal::RecentAgentActivity,
            StoredRefusal::RecentAgentActivity,
        ),
        (
            Refusal::PendingLegacyReuse,
            StoredRefusal::PendingLegacyReuse,
        ),
        (Refusal::PolicyChanged, StoredRefusal::PolicyChanged),
        (Refusal::PolicyGrace, StoredRefusal::PolicyGrace),
        (Refusal::SpendStopLifted, StoredRefusal::SpendStopLifted),
        (
            Refusal::EvidenceUnavailable,
            StoredRefusal::EvidenceUnavailable,
        ),
    ];
    for (refusal, before) in refusals {
        let (place, tag) = refusal_form(refusal);
        assert_eq!((place, json!(tag)), (before as u32, json!(before)));
        assert_eq!(json!(refusal), json!(before));
        assert_eq!(format!("{refusal:?}"), format!("{before:?}"));
    }
}
