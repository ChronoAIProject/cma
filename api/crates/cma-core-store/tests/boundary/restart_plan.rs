//! What a Restart continues, with real Agents, stored Stops, checkpoints and log entries.
use super::{
    agent_log_events::every_event,
    checkpoint_receipt::capturing,
    control_lineage::parents,
    receiver_pause::{binding, lease, revived},
    stop_evidence::{acknowledged, parts, rolled_back, COMPLETED},
    stop_runtime::{closed, lineage, stop_of, stopped},
};
use cma_core_store::{
    agent_control_lineage::snapshot::ControlSnapshot,
    agent_control_transaction::restart_plan::{
        interrupted_places, interrupted_turn, plan_transition, qualify_source, retained_stream,
    },
    agent_restart_predecessor::read_control_receipts,
    agent_restart_work::restart_operation_id,
    agent_stop_evidence::{OWNER_STOP_ACKNOWLEDGEMENT, ROLLBACK_STOP_FINALITY},
    agent_stop_runtime::FIELD,
    conversation_checkpoint_storage::{set_field, FIELD as CHECKPOINT},
};
use layer2_core::{
    operation::OperationClaim,
    sandbox::{
        lifecycle::MajorOpKind,
        store::{
            AgentControlStoreError, AgentControlTarget, AgentMessageCheckpoint,
            AgentRestartRequest, AgentRestartSource, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentUpdateOutcome, FirstMessageDelivery,
        FirstMessageRecord, Sandbox, SandboxStatus, WorkspaceStatus, WorktreeStatus,
    },
    Authorization, Caller, Capability, SubjectId,
};
use mongodb::bson::{doc, Document};
use serde_json::json;
use std::time::{Duration, SystemTime};

const REQUESTED: &str = "2027-01-01T00:00:00Z";
const STREAM: &str = "93111111-1111-4111-8111-11111111111a";

/// A stopped Agent with its parents, and the request to restart it.
pub(super) struct Case {
    pub(super) current: ControlSnapshot,
    pub(super) request: AgentRestartRequest,
}

impl Case {
    fn new(sandbox: Sandbox, agent: Agent, row: Document) -> Self {
        let (mut worktree, mut workspace) = parents();
        worktree.sandbox_id = sandbox.id.clone();
        worktree.status = WorktreeStatus::Ready;
        workspace.sandbox_id = sandbox.id.clone();
        worktree.revision = 11;
        workspace.revision = 12;
        let source = AgentRestartSource {
            conversation_id: "kept-conversation".into(),
            stop: stop_of(&agent, &row),
            qualified_runtime: None,
            worktree_revision: 11,
            workspace_revision: 12,
            sandbox_revision: sandbox.revision,
        };
        let request = AgentRestartRequest {
            target: AgentControlTarget::from(&agent),
            caller: Caller::new(
                agent.owner.clone(),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            claim: OperationClaim::new(
                SubjectId::new("owner"),
                "agent:owner-restart:agt_fixture",
                "restart-key",
                [1; 32],
                SystemTime::UNIX_EPOCH,
                Duration::ZERO,
            ),
            observed_process: Some(source),
            requested_at: REQUESTED.into(),
        };
        let receipts = doc! {"record": {"work": {"receipts": [], "cleanup_debt": []}}};
        let receipts = read_control_receipts(&receipts, &agent).unwrap();
        Self {
            current: ControlSnapshot {
                row,
                agent,
                receipts,
                worktree,
                workspace,
                sandbox,
            },
            request,
        }
    }

    fn source(&mut self) -> &mut AgentRestartSource {
        self.request.observed_process.as_mut().unwrap()
    }

    fn agent(&mut self) -> &mut Agent {
        &mut self.current.agent
    }

    fn qualified(&self) -> Result<&AgentRestartSource, AgentControlStoreError> {
        qualify_source(&self.current, &self.request, parts)
    }

    pub(super) fn planned(&self, interrupted: Option<u64>) -> Planned {
        let source = self.request.observed_process.as_ref().unwrap();
        plan_transition(&self.current, &self.request, source, interrupted)
    }
}

type Planned = Result<
    (
        Agent,
        layer2_core::sandbox::store::AgentRestartAcceptance,
        Vec<AgentLogEntry>,
    ),
    AgentControlStoreError,
>;

/// A Sandbox that still runs on the start on which the Agent was stopped.
fn running() -> Sandbox {
    let mut sandbox = revived().parent;
    sandbox.runtime = Some(binding(3, "first", "before"));
    sandbox
}

/// The Agent after the acknowledged Stop of its owner.
pub(super) fn owner_stop() -> Case {
    let sandbox = running();
    let (agent, row) = stopped(acknowledged(), &sandbox, 3, "first");
    Case::new(sandbox, agent, row)
}

/// The Agent after an unfinished Restart was stopped again.
pub(super) fn rollback_stop() -> Case {
    let sandbox = running();
    let (agent, row) = stopped(rolled_back(), &sandbox, 3, "first");
    Case::new(sandbox, agent, row)
}

/// The same Agent after a Pause and a Revive, with the proof that it stayed closed.
pub(super) fn later_runtime() -> Case {
    let closed = closed();
    let mut row = closed.row.clone();
    row.insert(FIELD, closed.proof());
    let sandbox = closed.revived.parent;
    let runtime = lineage(&sandbox, 4, "second");
    let mut case = Case::new(sandbox, closed.agent, row);
    case.source().qualified_runtime = Some(runtime);
    case
}

type Change = (&'static str, fn(&mut Case));

#[test]
fn a_restart_needs_its_own_stop_and_ready_parents() {
    let conflicts: [Change; 18] = [
        ("expected status", |case| {
            case.request.target.expected_status = AgentStatus::Ready;
        }),
        ("expected revision", |case| {
            case.request.target.expected_revision += 1;
        }),
        ("status", |case| {
            case.agent().status = AgentStatus::Restarting
        }),
        ("revision", |case| case.agent().revision += 1),
        ("workspace status", |case| {
            case.current.workspace.status = WorkspaceStatus::Removing;
        }),
        ("sandbox status", |case| {
            case.current.sandbox.status = SandboxStatus::Paused;
        }),
        ("credential", |case| {
            case.current.sandbox.credential.delivered = false;
        }),
        ("operation", |case| {
            let update = lease("update", MajorOpKind::UpdateSandboxImage, 10);
            case.current.sandbox.status = SandboxStatus::Rotating;
            case.current.sandbox.hydrate_operation_lease(Some(update));
            assert!(case.current.sandbox.in_flight_operation().is_some());
        }),
        ("capture", |case| {
            let capture = capturing().lifecycle.checkpoint_capture;
            assert!(capture.is_some());
            case.current.sandbox.lifecycle.checkpoint_capture = capture;
        }),
        ("worktree revision", |case| {
            case.source().worktree_revision += 1
        }),
        ("workspace revision", |case| {
            case.source().workspace_revision += 1
        }),
        ("sandbox revision", |case| {
            case.source().sandbox_revision += 1
        }),
        ("conversation", |case| {
            case.source().conversation_id.push('x')
        }),
        ("stop operation", |case| {
            case.source().stop.operation_id.push('x')
        }),
        ("stop fence", |case| {
            case.source().stop.originating_fence += 1
        }),
        ("stop time", |case| {
            case.source().stop.completed_at = "2026-09-05T00:00:45.0Z".into();
        }),
        ("runtime", |case| {
            let runtime = lineage(&case.current.sandbox, 3, "first");
            case.source().qualified_runtime = Some(runtime);
        }),
        ("running runtime", |case| {
            case.current.sandbox.runtime = Some(binding(4, "second", "before"));
        }),
    ];
    for whole in [owner_stop, rollback_stop] {
        let case = whole();
        assert_eq!(
            case.qualified(),
            Ok(case.request.observed_process.as_ref().unwrap())
        );
        for (name, change) in conflicts {
            let mut case = whole();
            change(&mut case);
            assert_eq!(
                case.qualified(),
                Err(AgentControlStoreError::Conflict),
                "{name}"
            );
        }
    }

    // A request that is out of date is refused before its missing proof is reported.
    let mut case = owner_stop();
    case.request.observed_process = None;
    let required = Err(AgentControlStoreError::RestartEvidenceRequired);
    assert_eq!(case.qualified(), required);
    case.agent().revision += 1;
    assert_eq!(case.qualified(), Err(AgentControlStoreError::Conflict));

    // A later start of the Sandbox has to be named as the one that kept the slot closed.
    let case = later_runtime();
    assert_eq!(
        case.qualified(),
        Ok(case.request.observed_process.as_ref().unwrap())
    );
    let others: [Change; 3] = [
        ("no runtime", |case| case.source().qualified_runtime = None),
        ("another start", |case| {
            let runtime = lineage(&case.current.sandbox, 4, "third");
            case.source().qualified_runtime = Some(runtime);
        }),
        ("no proof", |case| {
            case.current.row.remove(FIELD);
        }),
    ];
    for (name, change) in others {
        let mut case = later_runtime();
        change(&mut case);
        assert_eq!(
            case.qualified(),
            Err(AgentControlStoreError::Conflict),
            "{name}"
        );
    }
}

#[test]
fn an_acknowledged_stop_names_its_conversation_and_worktree() {
    let required = Err(AgentControlStoreError::RestartEvidenceRequired);
    let changes: [Change; 2] = [
        ("conversation", |case| {
            // The source and the Agent still agree with each other.
            case.source().conversation_id = "other".into();
            case.agent().conversation.conversation_id = Some("other".into());
        }),
        ("worktree", |case| case.agent().worktree_id.0.push('x')),
    ];
    for (name, change) in changes {
        let mut case = owner_stop();
        change(&mut case);
        assert_eq!(
            case.qualified(),
            Err(AgentControlStoreError::Conflict),
            "{name}"
        );
    }

    // An acknowledgement that cannot be read never falls back to the stopped Restart.
    let mut case = rollback_stop();
    case.current.row.insert(OWNER_STOP_ACKNOWLEDGEMENT, 7);
    let corrupt = case.qualified();
    assert!(matches!(corrupt, Err(AgentControlStoreError::Corrupt(_))));
    let mut case = rollback_stop();
    case.current.row.remove(ROLLBACK_STOP_FINALITY);
    assert_eq!(case.qualified(), required);
    let mut case = owner_stop();
    case.current.row.remove(OWNER_STOP_ACKNOWLEDGEMENT);
    assert_eq!(case.qualified(), required);
}

fn checkpoint(agent: &Agent, stream: &str) -> AgentMessageCheckpoint {
    AgentMessageCheckpoint {
        version: 1,
        update_id: "93111111-1111-4111-8111-111111111112".into(),
        update_fingerprint: "a".repeat(64),
        native_conversation_id: "kept-conversation".into(),
        runtime_generation: 2,
        active_turn: agent.conversation.active_turn,
        after_seq: agent.conversation.last_seq,
        assembly: Default::default(),
        outcome: AgentUpdateOutcome {
            appended: vec![],
            turn_closed: false,
        },
        output: Some(layer3_adapter::RuntimeOutputSource {
            stream_id: stream.into(),
            cursor: 3,
            native_conversation_id: "kept-conversation".into(),
            payload_sha256: "b".repeat(64),
        }),
    }
}

#[test]
fn a_stream_stays_with_its_conversation() {
    let mut agent = owner_stop().current.agent;
    agent.conversation.last_seq = 7;
    let read = |agent: &Agent, checkpoint: &AgentMessageCheckpoint| {
        let mut row = doc! {};
        set_field(&mut row, checkpoint).unwrap();
        retained_stream(&row, agent)
    };
    let kept = checkpoint(&agent, STREAM);
    let stream = uuid::Uuid::parse_str(STREAM).unwrap();
    assert_eq!(read(&agent, &kept).unwrap(), Some(stream));
    assert_eq!(retained_stream(&doc! {}, &agent).unwrap(), None);
    let malformed = retained_stream(&doc! {CHECKPOINT: 7}, &agent);
    assert!(matches!(malformed, Err(SandboxStoreError::Corrupt(_))));

    let changes: [(&str, fn(&mut Agent)); 5] = [
        ("later log", |agent| agent.conversation.last_seq = 6),
        ("next incarnation", |agent| {
            agent.conversation.runtime_generation = Some(3);
        }),
        ("no incarnation", |agent| {
            agent.conversation.runtime_generation = None;
        }),
        ("conversation", |agent| {
            agent.conversation.conversation_id = Some("other".into());
        }),
        ("no conversation", |agent| {
            agent.conversation.conversation_id = None;
        }),
    ];
    let noncanonical = checkpoint(&agent, &STREAM.to_uppercase());
    for (name, change) in changes {
        let mut other = agent.clone();
        change(&mut other);
        assert_eq!(read(&other, &kept).unwrap(), None, "{name}");
        // The stream of another conversation is not read at all.
        assert_eq!(read(&other, &noncanonical).unwrap(), None, "{name}");
    }
    agent.conversation.last_seq = 8;
    assert_eq!(read(&agent, &kept).unwrap(), Some(stream));

    let mut silent = kept.clone();
    silent.output = None;
    assert_eq!(read(&agent, &silent).unwrap(), None);
    let nil = checkpoint(&agent, "00000000-0000-0000-0000-000000000000");
    for damaged in [&noncanonical, &nil] {
        assert!(matches!(
            read(&agent, damaged),
            Err(SandboxStoreError::Corrupt(text)) if text == "invalid retained Restart stream"
        ));
    }
}

/// The Agent whose first message was sent with the third entry of a log of this length.
pub(super) fn sent(last: u64) -> Case {
    let mut case = owner_stop();
    let agent = case.agent();
    let mut first =
        FirstMessageRecord::new(&agent.creation_key, "Inspect the workspace", COMPLETED).unwrap();
    first.fence_dispatch(3, 1, COMPLETED.into()).unwrap();
    agent.conversation.first_message = Some(first);
    agent.conversation.last_seq = last;
    case
}

#[test]
fn an_open_first_message_needs_an_ended_turn() {
    let unsettled = Err(AgentControlStoreError::RestartTurnUnsettled);
    let places = |change: fn(&mut Agent), last: u64| {
        let mut case = sent(last);
        change(case.agent());
        interrupted_places(&case.current.agent)
    };
    assert_eq!(places(|_| {}, 5), Ok(Some([3, 4, 5])));
    assert_eq!(places(|_| {}, 9), Ok(Some([3, 8, 9])));
    assert_eq!(places(|_| {}, 4), unsettled);
    assert_eq!(places(|_| {}, 2), unsettled);
    let active = |agent: &mut Agent| agent.conversation.active_turn = Some(3);
    assert_eq!(places(active, 5), unsettled);
    let unsent = |agent: &mut Agent| {
        let first = agent.conversation.first_message.as_mut().unwrap();
        first.turn_sequence = None;
        first.state = FirstMessageDelivery::Queued;
    };
    assert_eq!(places(unsent, 5), unsettled);
    let failed = |agent: &mut Agent| agent.stop_reason = None;
    assert_eq!(places(failed, 5), unsettled);

    // Without an open first message the log is not asked, also while a turn is active.
    let none = |agent: &mut Agent| {
        agent.conversation.first_message = None;
        agent.conversation.active_turn = Some(3);
    };
    assert_eq!(places(none, 5), Ok(None));
    for state in [
        FirstMessageDelivery::Completed,
        FirstMessageDelivery::Failed,
    ] {
        let mut case = sent(5);
        case.agent().conversation.active_turn = Some(3);
        let first = case.agent().conversation.first_message.as_mut();
        first.unwrap().state = state;
        assert_eq!(interrupted_places(&case.current.agent), Ok(None));
    }
}

/// The start and the interruption of this turn, and then the Stop of the owner.
pub(super) fn ended(turn: u64) -> [AgentLogEntry; 3] {
    let agent = owner_stop().current.agent.id;
    let entry = |seq, at: &str, kind| AgentLogEntry {
        agent_id: agent.clone(),
        seq,
        appended_at: at.into(),
        kind,
    };
    let started = AgentLogKind::TurnStarted {
        turn_sequence: turn,
        model: None,
        origin_key: None,
    };
    let reason = "owner".into();
    [
        entry(turn, "2026-09-05T00:00:40Z", started),
        entry(
            turn + 1,
            COMPLETED,
            AgentLogKind::TurnInterrupted {
                turn_sequence: turn,
            },
        ),
        entry(turn + 2, COMPLETED, AgentLogKind::Stopped { reason }),
    ]
}

#[test]
fn three_entries_prove_an_interrupted_turn() {
    let unsettled = Err(AgentControlStoreError::RestartTurnUnsettled);
    let agent = owner_stop().current.agent;
    assert_eq!(agent.stopped_at.as_deref(), Some(COMPLETED));
    let entries = ended(3);
    assert_eq!(interrupted_turn(&agent, 3, &entries), Ok(3));
    assert_eq!(interrupted_turn(&agent, 4, &entries), unsettled);
    assert_eq!(interrupted_turn(&agent, 3, &entries[..2]), unsettled);
    let four = [&entries[..], &entries[2..]].concat();
    assert_eq!(interrupted_turn(&agent, 3, &four), unsettled);

    let changes: [(&str, fn(&mut [AgentLogEntry; 3])); 6] = [
        ("start", |entries| entries[0] = ended(4)[0].clone()),
        ("interruption", |entries| entries[1] = ended(4)[1].clone()),
        ("order", |entries| {
            entries[1].appended_at = "2026-09-05T00:00:46Z".into();
        }),
        ("unreadable interruption", |entries| {
            entries[1].appended_at = "soon".into();
        }),
        ("stop time", |entries| {
            entries[2].appended_at = "2026-09-05T00:00:46Z".into();
        }),
        ("text of the stop time", |entries| {
            entries[2].appended_at = "2026-09-05T00:00:45.0Z".into();
        }),
    ];
    for (name, change) in changes {
        let mut entries = ended(3);
        change(&mut entries);
        assert_eq!(interrupted_turn(&agent, 3, &entries), unsettled, "{name}");
    }
    let mut unread = agent.clone();
    unread.stopped_at = Some("soon".into());
    let mut entries = ended(3);
    entries[2].appended_at = "soon".into();
    assert_eq!(interrupted_turn(&unread, 3, &entries), unsettled);
    unread.stopped_at = None;
    assert_eq!(interrupted_turn(&unread, 3, &ended(3)), unsettled);
}

/// The table gives every kind of entry at each of the three places.
#[test]
fn an_entry_of_another_kind_proves_nothing() {
    let agent = owner_stop().current.agent;
    for (place, own, turn) in [(0, "TurnStarted", 11), (1, "TurnInterrupted", 15)] {
        for (name, event) in every_event() {
            let mut entries = ended(turn);
            entries[place].kind = event;
            let proved = interrupted_turn(&agent, turn, &entries).is_ok();
            assert_eq!(proved, name == own, "{name} at {place}");
        }
    }
    for (name, event) in every_event() {
        // The Stop of this table has another reason than the owner.
        let mut entries = ended(3);
        entries[2].kind = event;
        assert!(interrupted_turn(&agent, 3, &entries).is_err(), "{name}");
    }
}

fn kinds(logs: &[AgentLogEntry]) -> Vec<(u64, AgentLogKind)> {
    logs.iter()
        .map(|entry| (entry.seq, entry.kind.clone()))
        .collect()
}

#[test]
fn a_plan_reserves_the_next_incarnation() {
    let mut case = owner_stop();
    case.agent().conversation.last_seq = 5;
    let (next, acceptance, logs) = case.planned(None).unwrap();
    assert!(logs.is_empty());
    assert_eq!(next.status, AgentStatus::Restarting);
    assert_eq!((next.revision, next.conversation.last_seq), (10, 5));
    assert_eq!(next.conversation.runtime_generation, Some(2));
    let source = case.request.observed_process.clone().unwrap();
    assert_eq!(
        acceptance.operation_id,
        restart_operation_id(&case.request.claim)
    );
    assert_eq!(acceptance.agent_id, next.id);
    assert_eq!(acceptance.worktree_id, next.worktree_id);
    assert_eq!(acceptance.revision, 10);
    assert_eq!(acceptance.accepted_at, REQUESTED);
    assert_eq!(acceptance.next_incarnation, 3);
    assert_eq!(
        acceptance.predecessor_stop_operation,
        source.stop.operation_id
    );
    assert_eq!(acceptance.source, Some(source));

    // An open turn ends with the Restart, after the text that was already published.
    let interrupted = AgentLogKind::TurnInterrupted { turn_sequence: 3 };
    case.agent().conversation.active_turn = Some(3);
    let (next, _, logs) = case.planned(None).unwrap();
    assert_eq!(kinds(&logs), [(6, interrupted.clone())]);
    assert_eq!(next.conversation.last_seq, 6);
    assert_eq!(next.conversation.active_turn, None);
    assert!(logs
        .iter()
        .all(|entry| entry.agent_id == next.id && entry.appended_at == REQUESTED));
    let mut published = checkpoint(&case.current.agent, STREAM);
    published.assembly = serde_json::from_value(json!({
        "message_id": null, "content": "answer", "text_published": true,
        "prompt_evidence": false, "live_message": null, "live_thought": null,
    }))
    .unwrap();
    set_field(&mut case.current.row, &published).unwrap();
    let (next, _, logs) = case.planned(None).unwrap();
    let content = "answer".into();
    let answer = AgentLogKind::AgentMessage { content };
    assert_eq!(kinds(&logs), [(6, answer), (7, interrupted.clone())]);
    assert_eq!(next.conversation.last_seq, 7);
    case.current.row.insert(CHECKPOINT, 7);
    let corrupt = case.planned(None);
    assert!(matches!(corrupt, Err(AgentControlStoreError::Corrupt(_))));

    // An open first message fails with the turn that was interrupted.
    let changed = AgentLogKind::FirstMessageChanged {
        state: FirstMessageDelivery::Failed,
        recovery_generation: 0,
    };
    let mut case = sent(5);
    let (next, _, logs) = case.planned(Some(3)).unwrap();
    assert_eq!(kinds(&logs), [(6, changed.clone())]);
    let first = next.conversation.first_message.unwrap();
    assert_eq!(first.state, FirstMessageDelivery::Failed);
    case.agent().conversation.active_turn = Some(3);
    let (_, _, logs) = case.planned(Some(3)).unwrap();
    assert_eq!(kinds(&logs), [(6, interrupted), (7, changed)]);

    // Without a next incarnation nothing is planned.
    for present in [None, Some(u64::MAX)] {
        let mut case = owner_stop();
        case.agent().conversation.runtime_generation = present;
        let refused = case.planned(None);
        assert_eq!(refused, Err(AgentControlStoreError::Conflict));
    }
}

#[test]
fn a_refused_plan_names_its_turn() {
    for (active, interrupted, expected) in [
        (None, None, AgentControlStoreError::Conflict),
        (Some(3), None, AgentControlStoreError::RestartTurnUnsettled),
        (None, Some(3), AgentControlStoreError::RestartTurnUnsettled),
        (
            Some(3),
            Some(3),
            AgentControlStoreError::RestartTurnUnsettled,
        ),
    ] {
        let mut case = if interrupted.is_some() {
            sent(5)
        } else {
            owner_stop()
        };
        case.agent().conversation.last_seq = 5;
        case.agent().conversation.active_turn = active;
        assert!(case.planned(interrupted).is_ok());
        case.current.worktree.status = WorktreeStatus::Creating;
        assert_eq!(case.planned(interrupted), Err(expected));
    }
    // Another turn than the one of the first message is not its interruption.
    let refused = sent(5).planned(Some(4));
    assert_eq!(refused, Err(AgentControlStoreError::RestartTurnUnsettled));
}
