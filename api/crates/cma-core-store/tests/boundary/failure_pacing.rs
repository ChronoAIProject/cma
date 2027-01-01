use cma_core_store::agent_failure_pacing::{
    command_generation,
    rules::{
        agent_unchanged, connection_failure_step, failure_evidence, latest_delay, paced_ready,
        pacing_applies, pacing_base, pacing_delay, pacing_repeats, parent_unchanged, FailedRetry,
        FailureEvidence, LatestDelay, ObservedParents, PacedWork, StoredPacing,
    },
    Decision,
};
use mongodb::bson::{doc, Bson, Document};

const OUTAGE: &str = "agent_runtime_unavailable";
const PARENTS: ObservedParents = ObservedParents {
    command_generation: 2,
    sandbox: 3,
    workspace: 4,
    worktree: 5,
};
const STORED: StoredPacing<'static> = StoredPacing {
    class: OUTAGE,
    agent_revision: 10,
    parents: PARENTS,
    attempts: 6,
    repeats: 1,
    ready_at: "2026-09-05T00:30:05Z",
    until: Some(400),
};

#[test]
fn the_stored_counter_keeps_its_exact_type() {
    let read = |value: Bson| command_generation(&doc! {"agent_command_admission_fence": value});
    assert_eq!(command_generation(&Document::new()), Some(0));
    assert_eq!(read(Bson::Int64(7)), Some(7));
    assert_eq!(read(Bson::Int64(-1)), None);
    assert_eq!(read(Bson::Int32(7)), None);
    assert_eq!(read(Bson::Null), None);
}

#[test]
fn only_the_two_named_failures_have_a_first_delay() {
    let retry = FailedRetry {
        class: OUTAGE,
        reattachable: true,
        leased: false,
        appended_at: Some(100),
        ready_at: Some(105),
    };
    assert_eq!(pacing_base(&retry), Some(5));
    let parent = FailedRetry {
        class: "agent_parent_not_ready",
        ..retry
    };
    assert_eq!(pacing_base(&parent), Some(5));
    for refused in [
        FailedRetry {
            class: "agent_open_failed",
            ..retry
        },
        FailedRetry {
            reattachable: false,
            ..retry
        },
        FailedRetry {
            leased: true,
            ..retry
        },
        FailedRetry {
            appended_at: None,
            ..retry
        },
        FailedRetry {
            ready_at: Some(100),
            ..retry
        },
        FailedRetry {
            ready_at: Some(400),
            ..retry
        },
    ] {
        assert_eq!(pacing_base(&refused), None, "{refused:?}");
    }
}

#[test]
fn exactly_one_observation_is_evidence() {
    use FailureEvidence::{PublishedLog, RepeatedMarker};
    assert_eq!(failure_evidence(1, false), Some(PublishedLog));
    assert_eq!(failure_evidence(0, true), Some(RepeatedMarker));
    for (logs, repeated) in [(0, false), (1, true), (2, false), (2, true)] {
        assert_eq!(failure_evidence(logs, repeated), None);
    }
}

#[test]
fn only_the_historical_connection_step_is_a_failure() {
    let step = connection_failure_step;
    assert!(step(Some("work_step_failed"), Some("publish_connection")));
    assert!(!step(Some("work_step_failed"), Some("open_conversation")));
    assert!(!step(
        Some("work_step_completed"),
        Some("publish_connection")
    ));
    assert!(!step(None, Some("publish_connection")));
}

#[test]
fn only_the_preceding_failure_continues_the_delay() {
    let repeats = |stored| pacing_repeats(stored, OUTAGE, &PARENTS, 12, 7);
    assert_eq!(repeats(None), 0);
    assert_eq!(repeats(Some(STORED)), 2);
    let capped = StoredPacing {
        repeats: 4,
        ..STORED
    };
    assert_eq!(repeats(Some(capped)), 4);
    for other in [
        StoredPacing {
            class: "agent_parent_not_ready",
            ..STORED
        },
        StoredPacing {
            agent_revision: 11,
            ..STORED
        },
        StoredPacing {
            agent_revision: u64::MAX,
            ..STORED
        },
        StoredPacing {
            attempts: 7,
            ..STORED
        },
        StoredPacing {
            repeats: 5,
            ..STORED
        },
        StoredPacing {
            parents: ObservedParents {
                sandbox: 4,
                ..PARENTS
            },
            ..STORED
        },
    ] {
        assert_eq!(repeats(Some(other)), 0, "{other:?}");
    }
}

#[test]
fn each_repeat_doubles_the_delay_up_to_five_minutes() {
    let delays: Vec<_> = (0..=5).map(|repeats| pacing_delay(20, repeats)).collect();
    assert_eq!(delays, [20, 40, 80, 160, 300, 300]);
    assert_eq!(pacing_delay(u64::MAX, 4), 300);
}

#[test]
fn a_hint_delays_only_its_own_attempt() {
    let work = PacedWork {
        reattachable: true,
        ready_at: STORED.ready_at,
        attempts: 6,
    };
    for (now, expected) in [
        (Some(99), false),
        (Some(100), true),
        (Some(399), true),
        (Some(400), false),
        (None, false),
    ] {
        assert_eq!(pacing_applies(&STORED, &work, now), expected, "{now:?}");
    }
    let next = PacedWork {
        attempts: 7,
        ..work
    };
    assert!(!pacing_applies(&STORED, &next, Some(100)));
    let moved = PacedWork {
        ready_at: "2026-09-05T00:30:06Z",
        ..work
    };
    assert!(!pacing_applies(&STORED, &moved, Some(100)));
}

#[test]
fn one_changed_revision_wakes_the_work() {
    assert!(agent_unchanged(&STORED, 10, Some(2)));
    assert!(!agent_unchanged(&STORED, 11, Some(2)));
    assert!(!agent_unchanged(&STORED, 10, Some(3)));
    assert!(!agent_unchanged(&STORED, 10, None));
    assert!(parent_unchanged(3, Some(3), Some(3)));
    assert!(!parent_unchanged(3, Some(4), Some(3)));
    assert!(!parent_unchanged(3, Some(3), Some(4)));
    assert!(!parent_unchanged(3, None, Some(3)));
}

#[test]
fn the_latest_delay_ends_in_five_minutes() {
    let end = |seconds| match latest_delay("now", seconds) {
        LatestDelay::Second(second) => Ok(second),
        LatestDelay::Unread(now) => Err(now),
    };
    assert_eq!(end(Some(0)), Ok(300));
    assert_eq!(end(Some(u64::MAX - 300)), Ok(u64::MAX));
    assert_eq!(end(Some(u64::MAX - 299)), Ok(u64::MAX));
    assert_eq!(end(None), Err("now"));
}

#[test]
fn only_a_quiet_running_agent_reattaches() {
    use cma_core_store::agent_failure_pacing::retained_recovery_eligible;
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        Agent, AgentStatus, AgentStopReason,
    };

    let with = |change: &dyn Fn(&mut Agent)| {
        let mut agent = super::retained_decisions::agent();
        agent.status = AgentStatus::Ready;
        agent.requested_stop_reason = None;
        agent.hydrate_operation_lease(None);
        agent.conversation.conversation_id = Some("conversation".into());
        agent.conversation.runtime_generation = Some(1);
        change(&mut agent);
        retained_recovery_eligible(&agent)
    };
    assert!(with(&|_| ()));
    for (status, runs) in [
        (AgentStatus::Starting, false),
        (AgentStatus::Ready, true),
        (AgentStatus::Working, true),
        (AgentStatus::WaitingApproval, true),
        (AgentStatus::Paused, false),
        (AgentStatus::Stopping, false),
        (AgentStatus::Stopped, false),
        (AgentStatus::Restarting, false),
        (AgentStatus::Deleting, false),
        (AgentStatus::Failed, false),
        (AgentStatus::Deleted, false),
    ] {
        assert_eq!(with(&|agent| agent.status = status), runs, "{status:?}");
    }
    for (name, kept) in [
        (None, false),
        (Some(String::new()), false),
        (Some("  ".into()), false),
        (Some(" a ".into()), true),
        (Some("a".repeat(512)), true),
        (Some("a".repeat(513)), false),
        // Blanks around the name count towards its length.
        (Some(format!("{} ", "a".repeat(512))), false),
    ] {
        assert_eq!(
            with(&|agent| agent.conversation.conversation_id.clone_from(&name)),
            kept,
            "{name:?}"
        );
    }
    for (generation, kept) in [(None, false), (Some(0), false), (Some(2), true)] {
        assert_eq!(
            with(&|agent| agent.conversation.runtime_generation = generation),
            kept
        );
    }
    assert!(!with(
        &|agent| agent.requested_stop_reason = Some(AgentStopReason::Owner)
    ));
    let held = |kind, phase, last_fence| {
        with(&|agent| {
            let mut lease =
                ActiveOpLease::successor(None, "1".into(), kind, "member".into(), 1_000).unwrap();
            (lease.op_fence, lease.phase) = (3, phase);
            agent.hydrate_operation_lease(Some(lease));
            agent.hydrate_operation_fence(last_fence);
        })
    };
    assert!(held(MajorOpKind::Turn, OpExecPhase::Executing, 3));
    assert!(!held(MajorOpKind::Turn, OpExecPhase::Executing, 4));
    assert!(!held(MajorOpKind::Turn, OpExecPhase::FencingRollback, 3));
    assert!(!held(MajorOpKind::StopAgent, OpExecPhase::Executing, 3));
}

#[test]
fn a_hint_sets_the_ready_time() {
    let ready = |decision| paced_ready(decision, "stored", "now");
    assert_eq!(ready(Decision::Ordinary), Some("stored"));
    assert_eq!(ready(Decision::Wake), Some("now"));
    assert_eq!(ready(Decision::Hold), None);
}
