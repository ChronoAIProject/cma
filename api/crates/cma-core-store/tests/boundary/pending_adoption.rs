//! The first adoption of an Agent log continues only its own publication on unchanged parents.
use super::adoption_witness::starting;
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::observations::rules::ReportedDisposition,
    agent_log_segments::{
        transaction_scope::TransactionScope,
        writer_gate::{GateName, GateRecord, Policy},
        TransactionLogError,
    },
    agent_worker_transaction::{
        adoption_witness::{
            identity,
            rules::{ReplacementFence, StepFacts},
            unavailable, State, Witness, FIELD,
        },
        pending_adoption::{
            is_publication,
            lineage::{fence_replacement, read, Lineage},
            rules::*,
        },
    },
    work_schema::envelope::query,
    workspaces::workspace_document,
    worktrees::worktree_document,
    DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::{CapacityRecoveryContext, CapacityRecoveryDisposition},
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentWorkMutation, AgentWorkPublicationLineage, SandboxStoreError, VersionedWorktree},
    Agent, AgentLogKind, AgentStatus, Sandbox, SandboxEventKind, SandboxStatus, Workspace,
    Worktree, WorktreeStatus,
};
use mongodb::bson::{doc, serialize_to_document, Document};

const AT: &str = "2026-09-05T00:31:00Z";
const PARENTS: [&str; 3] = ["sandboxes", "workspaces", "worktrees"];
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

/// An Agent whose Restart has reached the connection of its conversation.
fn restarting() -> Agent {
    let mut agent = starting();
    agent.status = AgentStatus::Restarting;
    agent.conversation.conversation_id = Some("conversation".into());
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::RestartAgent,
        "worker".into(),
        1_000,
    )
    .unwrap();
    // The year 2100, so the real clock never reaches it.
    lease.lease_until_ms = 4_102_444_800_000;
    lease.deadline_at_ms = 4_102_444_805_000;
    agent.hydrate_operation_lease(Some(lease));
    agent
}

pub(super) fn publication(current: &Agent, agent_logs: Vec<AgentLogKind>) -> AgentWorkMutation {
    let mut next = current.clone();
    next.status = AgentStatus::Ready;
    next.hydrate_operation_lease(None);
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: "worker".into(),
        fence: current.operation_fence(),
        agent: next,
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs,
    }
}

pub(super) fn opened(from: AgentStatus, to: AgentStatus) -> Vec<AgentLogKind> {
    vec![
        AgentLogKind::ConversationOpened {
            conversation_id: "conversation".into(),
            runtime_generation: 4,
        },
        AgentLogKind::StatusChanged { from, to },
    ]
}

pub(super) fn sandbox() -> Sandbox {
    let mut sandbox = super::retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox
}

pub(super) fn workspace() -> Workspace {
    super::workspace_removal_children::workspace()
}

pub(super) fn worktree(agent: &Agent) -> Worktree {
    Worktree {
        id: agent.worktree_id.clone(),
        agent_id: Some(agent.id.clone()),
        workspace_id: agent.workspace_id.clone(),
        sandbox_id: agent.sandbox_id.clone(),
        owner: agent.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "f".repeat(40),
        status: WorktreeStatus::Ready,
        revision: 4,
    }
}

/// The row of the peer carries only the revision; the application decodes its own Sandbox rows.
pub(super) fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let revision = row
        .get_i64("revision")
        .map_err(|_| SandboxStoreError::Corrupt("sandbox fixture".into()))?;
    let mut sandbox = sandbox();
    sandbox.revision = revision as u64;
    Ok(sandbox)
}

/// The stored parents in the order in which they are read.
pub(super) fn parents(agent: &Agent) -> [Option<Document>; 3] {
    [
        Some(doc! {"_id": agent.sandbox_id.as_str(), "revision": sandbox().revision as i64}),
        Some(workspace_document(&workspace()).unwrap()),
        Some(worktree_document(&worktree(agent)).unwrap()),
    ]
}

/// A peer with these parents. The write to `moved` matches no row.
async fn storing(rows: [Option<Document>; 3], moved: Option<&'static str>) -> Peer {
    Peer::start(move |command| {
        if let Ok(collection) = command.get_str("find") {
            let at = PARENTS.iter().position(|name| *name == collection)?;
            return found(command, rows[at].iter().cloned().collect());
        }
        let collection = command.get_str("update").ok()?;
        let count = i32::from(moved != Some(collection));
        Some(doc! {"ok": 1, "n": count, "nModified": count})
    })
    .await
}

async fn lineage(peer: &Peer, agent: &Agent) -> Result<Lineage, ApplyError> {
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    read(&peer.store(), agent, read_sandbox, &mut scope).await
}

fn domain<T>(answer: Result<T, ApplyError>) -> SandboxStoreError {
    match answer {
        Err(ApplyError::Domain(error)) => error,
        Err(ApplyError::Driver(error)) => panic!("{error}"),
        Err(ApplyError::AgentDuplicate) => panic!("no Agent is inserted here"),
        Ok(_) => panic!("the step was accepted"),
    }
}

fn held<'a>(kind: MajorOpKind, owner: &'a str) -> WorkerLease<'a> {
    WorkerLease {
        kind,
        phase: OpExecPhase::Executing,
        owner,
        fence: 3,
        until_ms: 9_000,
        deadline_ms: 9_000,
    }
}

const WORKER: Publisher<'static> = Publisher {
    holder: "worker",
    fence: 3,
};

fn quiet() -> Change<'static> {
    Change {
        status: (AgentStatus::Restarting, AgentStatus::Ready),
        conversation: (Some("one"), Some("one")),
        generation: (Some(4), Some(4)),
        last_seq: (9, 9),
        same_receipts: true,
        next_leased: false,
        events: PublishedEvents::Nothing,
        worktree_changed: false,
        sandbox_event: false,
    }
}

#[test]
fn a_missing_name_agrees_only_with_a_missing_name() {
    let names = [None, Some(""), Some("one"), Some("two")];
    for stored in names {
        for given in names {
            assert_eq!(same_name(stored, given), stored == given);
        }
    }
}

#[test]
fn a_lease_ends_at_its_first_millisecond() {
    let lease = |until_ms, deadline_ms| WorkerLease {
        until_ms,
        deadline_ms,
        ..held(MajorOpKind::StartAgent, "worker")
    };
    for (until, deadline, holds) in [
        (5_001, 5_001, true),
        (5_000, 9_000, false),
        (9_000, 5_000, false),
        (-1, 9_000, false),
    ] {
        let lease = Some(lease(until, deadline));
        assert_eq!(lease_held(lease, &WORKER, Some(5)), holds, "{until}");
    }
    let live = Some(lease(i64::MAX, i64::MAX));
    let last = i64::MAX as u64 / 1_000;
    assert!(lease_held(live, &WORKER, Some(last)));
    // The next second has no stored number of milliseconds.
    assert!(!lease_held(live, &WORKER, Some(last + 1)));
    assert!(!lease_held(live, &WORKER, Some(u64::MAX)));
    assert!(!lease_held(live, &WORKER, None));
    assert!(!lease_held(None, &WORKER, Some(5)));
    for (holder, fence) in [("other", 3), ("worker", 2), ("worker", 4)] {
        assert!(!lease_held(live, &Publisher { holder, fence }, Some(5)));
    }
}

#[test]
fn a_restart_completes_only_its_connection() {
    let own = held(MajorOpKind::RestartAgent, "worker");
    assert!(connection_completes(Some(own), &WORKER, &quiet()));
    assert!(!connection_completes(None, &WORKER, &quiet()));
    for lease in [
        held(MajorOpKind::StartAgent, "worker"),
        held(MajorOpKind::RestartAgent, "other"),
        WorkerLease { fence: 4, ..own },
        WorkerLease {
            phase: OpExecPhase::FencingRollback,
            ..own
        },
    ] {
        assert!(!connection_completes(Some(lease), &WORKER, &quiet()));
    }
    for before in STATUSES {
        for after in STATUSES {
            let change = Change {
                status: (before, after),
                ..quiet()
            };
            let ready = (before, after) == (AgentStatus::Restarting, AgentStatus::Ready);
            assert_eq!(connection_completes(Some(own), &WORKER, &change), ready);
        }
    }
}

#[test]
fn each_changed_field_ends_the_connection_of_a_restart() {
    let current = restarting();
    let good = publication(&current, vec![]);
    assert!(is_publication(&current, &good));
    let changes: [(&str, fn(&mut AgentWorkMutation, &Agent)); 9] = [
        ("holder", |m, _| m.holder = "other".into()),
        ("fence", |m, _| m.fence += 1),
        ("status", |m, _| m.agent.status = AgentStatus::Working),
        ("lease", |m, a| {
            m.agent
                .hydrate_operation_lease(a.operation_lease().cloned())
        }),
        ("conversation", |m, _| {
            m.agent.conversation.conversation_id = Some("other".into())
        }),
        ("last sequence", |m, _| m.agent.conversation.last_seq += 1),
        ("events", |m, _| m.agent_logs = vec![AgentLogKind::Deleted]),
        ("worktree", |m, a| {
            m.worktree = Some(VersionedWorktree {
                expected_revision: 4,
                worktree: worktree(a),
            })
        }),
        ("Sandbox event", |m, _| {
            m.sandbox_event = Some(SandboxEventKind::Created)
        }),
    ];
    for (name, change) in changes {
        let mut mutation = good.clone();
        change(&mut mutation, &current);
        assert!(!is_publication(&current, &mutation), "{name}");
    }
    let mut unnamed = current.clone();
    unnamed.conversation.conversation_id = None;
    assert!(!is_publication(&unnamed, &publication(&unnamed, vec![])));
    let mut settled = current;
    settled.hydrate_operation_lease(None);
    assert!(!is_publication(&settled, &good));
}

#[test]
fn only_a_start_or_a_restart_is_adopted() {
    let own = Some(held(MajorOpKind::RestartAgent, "worker"));
    for from in STATUSES {
        for to in STATUSES {
            let change = Change {
                events: PublishedEvents::Opened(from, to),
                ..quiet()
            };
            let start = (from, to) == (AgentStatus::Starting, AgentStatus::Ready);
            assert_eq!(adoptable(own, &WORKER, &change), start, "{from:?} {to:?}");
            assert_eq!(adoptable(None, &WORKER, &change), start, "{from:?} {to:?}");
        }
    }
    assert!(adoptable(own, &WORKER, &quiet()));
    assert!(!adoptable(None, &WORKER, &quiet()));
    let other = Change {
        events: PublishedEvents::Other,
        ..quiet()
    };
    assert!(!adoptable(own, &WORKER, &other));
}

#[test]
fn every_list_of_events_has_its_name() {
    // A Restart accepts no event at all, and an opening is accepted from any Agent.
    let restart = restarting();
    let start = starting();
    let accepted = |events: Vec<AgentLogKind>| {
        [&restart, &start].map(|agent| is_publication(agent, &publication(agent, events.clone())))
    };
    assert_eq!(accepted(vec![]), [true, false]);
    for (name, event) in super::agent_log_events::every_event() {
        assert_eq!(accepted(vec![event.clone()]), [false; 2], "{name}");
        let [open, ready] = opened(AgentStatus::Starting, AgentStatus::Ready)
            .try_into()
            .unwrap();
        let first = accepted(vec![event.clone(), ready.clone()]);
        assert_eq!(first, [name == "ConversationOpened"; 2], "{name} first");
        // The sample status change of the list goes from ready to working.
        let second = accepted(vec![open.clone(), event.clone()]);
        assert_eq!(second, [false; 2], "{name} second");
        assert_eq!(accepted(vec![open, ready, event]), [false; 2], "{name}");
    }
    for from in STATUSES {
        for to in STATUSES {
            let start = (from, to) == (AgentStatus::Starting, AgentStatus::Ready);
            assert_eq!(accepted(opened(from, to)), [start; 2], "{from:?} {to:?}");
            let mut reversed = opened(from, to);
            reversed.reverse();
            assert_eq!(accepted(reversed), [false; 2], "{from:?} {to:?}");
        }
    }
}

#[test]
fn a_worker_continues_only_what_it_has_read() {
    let start = StepFacts {
        status: AgentStatus::Starting,
        operation: Some((MajorOpKind::StartAgent, OpExecPhase::Executing)),
        original_open: Some("open"),
        conversation: Some("one"),
        stopping: None,
        deleted_at: None,
    };
    let restart = StepFacts {
        status: AgentStatus::Restarting,
        operation: Some((MajorOpKind::RestartAgent, OpExecPhase::Executing)),
        ..start
    };
    let own = Some(held(MajorOpKind::StartAgent, "worker"));
    let again = Some(held(MajorOpKind::RestartAgent, "worker"));
    let open = Change {
        events: PublishedEvents::Opened(AgentStatus::Starting, AgentStatus::Ready),
        ..quiet()
    };
    let continues = |step: &StepFacts<'_>, revision, lease, now, change: &Change<'_>| {
        source_continues(step, revision, lease, &WORKER, now, change)
    };
    let now = Some(5);
    assert!(continues(&start, (7, 7), own, now, &open));
    assert!(continues(&restart, (7, 7), again, now, &quiet()));
    // Each step has its own events.
    assert!(!continues(&start, (7, 7), own, now, &quiet()));
    assert!(!continues(&restart, (7, 7), again, now, &open));
    // The Agent has moved on, or the lease has ended.
    assert!(!continues(&start, (8, 7), own, now, &open));
    assert!(!continues(&start, (7, 7), own, Some(9), &open));
    assert!(!continues(&start, (7, 7), own, None, &open));
    assert!(!continues(&start, (7, 7), None, now, &open));
    let stopping = StepFacts {
        stopping: Some("owner"),
        ..start
    };
    assert!(!continues(&stopping, (7, 7), own, now, &open));
    for change in [
        Change {
            conversation: (Some("one"), Some("two")),
            ..open
        },
        Change {
            conversation: (None, Some("one")),
            ..open
        },
        Change {
            generation: (Some(4), Some(5)),
            ..open
        },
        Change {
            generation: (Some(4), None),
            ..open
        },
        Change {
            same_receipts: false,
            ..open
        },
    ] {
        assert!(!continues(&start, (7, 7), own, now, &change), "{change:?}");
    }
    for conversation in [(None, None), (Some("two"), Some("two"))] {
        let change = Change {
            conversation,
            generation: (None, None),
            ..open
        };
        assert!(continues(&start, (7, 7), own, now, &change));
    }
}

#[test]
fn only_a_startup_is_judged_with_its_own_worktree() {
    assert_eq!(judged_worktree(true, 1, Some(2)), 2);
    assert_eq!(judged_worktree(true, 1, None), 1);
    assert_eq!(judged_worktree(false, 1, Some(2)), 1);
    assert_eq!(judged_worktree(false, 1, None), 1);
}

#[test]
fn only_original_work_continues() {
    use ReportedDisposition as D;
    for (disposition, continues) in [
        (D::ContinueOriginalWork, true),
        (D::EvidenceRequired, false),
        (D::ParentRecoveryRequired, false),
        (D::ParentNotReady, false),
        (D::CleanupOnly, false),
        (D::TerminalPreserved, false),
        (D::LeaseActive, false),
        (D::NotCapacityFailure, false),
        (D::LineageMismatch, false),
        (D::InvalidState, false),
        (D::NativeIdentityRequired, false),
        (D::HomeIdentityRequired, false),
        (D::OpenReceiptRequired, false),
        (D::EffectReconciliationRequired, false),
        (D::FailureEvidenceMismatch, false),
        (D::SourceChanged, false),
    ] {
        assert_eq!(original_work_continues(disposition), continues);
    }
}

/// `Lineage::require` classifies the Agent without its lease. Layer 2 has no
/// original work for an Agent without a lease, whatever its status is.
#[test]
fn an_agent_without_its_lease_has_no_original_work() {
    let (sandbox, workspace) = (sandbox(), workspace());
    for source in [starting(), restarting()] {
        for status in STATUSES {
            let mut agent = source.clone();
            agent.status = status;
            agent.hydrate_operation_lease(None);
            let context = CapacityRecoveryContext {
                agent: &agent,
                sandbox: &sandbox,
                workspace: &workspace,
                worktree: &worktree(&agent),
            };
            let answer = context.classify(AT);
            assert_ne!(answer, CapacityRecoveryDisposition::ContinueOriginalWork);
            assert_ne!(answer, CapacityRecoveryDisposition::LineageMismatch);
        }
    }
}

#[test]
fn a_retired_witness_needs_its_lineage() {
    assert_eq!(replacement_answer::<u8>(None), Replacement::Answer(true));
    for (fence, answer) in [
        (ReplacementFence::Allow, Replacement::Answer(true)),
        (ReplacementFence::Refuse, Replacement::Answer(false)),
        (ReplacementFence::Unreadable, Replacement::Answer(false)),
        (ReplacementFence::CheckLineage, Replacement::Compare(7)),
    ] {
        assert_eq!(replacement_answer(Some((fence, 7))), answer);
    }
}

#[tokio::test]
async fn every_parent_is_read_before_one_is_decoded() {
    let agent = starting();
    let peer = storing(parents(&agent), None).await;
    let revisions = lineage(&peer, &agent).await.ok().unwrap().revisions();
    let [sandbox, workspace, tree] = [
        sandbox().revision,
        workspace().revision,
        worktree(&agent).revision,
    ];
    assert_eq!(revisions.sandbox_revision, sandbox);
    assert_eq!(revisions.workspace_revision, workspace);
    assert_eq!(revisions.worktree_revision, tree);
    assert_eq!(revisions.lineage, AgentWorkPublicationLineage::Authorized);
    let sent = peer.sent();
    let ids = [
        agent.sandbox_id.as_str(),
        agent.workspace_id.as_str(),
        agent.worktree_id.as_str(),
    ];
    assert_eq!(sent.len(), 3);
    for (command, (name, id)) in sent.iter().zip(PARENTS.iter().zip(ids)) {
        assert_eq!(command.get_str("find").unwrap(), *name);
        assert_eq!(command.get_document("filter").unwrap(), &doc! {"_id": id});
        assert_eq!(command.get("txnNumber"), sent[0].get("txnNumber"));
        assert!(!command.get_bool("autocommit").unwrap());
    }
    for at in 0..PARENTS.len() {
        let mut rows = parents(&agent);
        rows[at] = None;
        let peer = storing(rows, None).await;
        assert_eq!(domain(lineage(&peer, &agent).await), unavailable());
        assert_eq!(peer.sent().len(), at + 1, "{}", PARENTS[at]);

        let mut rows = parents(&agent);
        rows[at] = Some(doc! {"_id": "unreadable"});
        let peer = storing(rows, None).await;
        let error = domain(lineage(&peer, &agent).await);
        assert!(matches!(error, SandboxStoreError::Corrupt(_)), "{error:?}");
        assert_eq!(peer.sent().len(), 3, "{}", PARENTS[at]);
    }
}

#[tokio::test]
async fn every_parent_is_held_at_its_revision() {
    let agent = starting();
    for (writes, moved) in [None, Some(PARENTS[0]), Some(PARENTS[1]), Some(PARENTS[2])]
        .into_iter()
        .enumerate()
    {
        let peer = storing(parents(&agent), moved).await;
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let store = peer.store();
        let lineage = read(&store, &agent, read_sandbox, &mut scope).await;
        let lineage = lineage.ok().unwrap();
        peer.sent();
        let answer = lineage.fence(&store, &agent, &mut scope).await;
        let sent = peer.sent();
        if moved.is_some() {
            assert_eq!(domain(answer), unavailable());
            assert_eq!(sent.len(), writes, "no write follows {moved:?}");
            continue;
        }
        assert!(answer.is_ok());
        assert_eq!(sent.len(), 3);
        let held = [
            (agent.sandbox_id.as_str(), sandbox().revision),
            (agent.workspace_id.as_str(), workspace().revision),
            (agent.worktree_id.as_str(), worktree(&agent).revision),
        ];
        for (command, (name, (id, revision))) in sent.iter().zip(PARENTS.iter().zip(held)) {
            assert_eq!(command.get_str("update").unwrap(), *name);
            assert!(!command.get_bool("autocommit").unwrap());
            let updates = command.get_array("updates").unwrap();
            assert_eq!(updates.len(), 1);
            let update = updates[0].as_document().unwrap();
            let raise = doc! {"$inc": {"capacity_recovery_fence": 1_i64}};
            assert_eq!(update.get_document("u").unwrap(), &raise);
            let mut filter = doc! {
                "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": revision as i64, "record.revision": revision as i64,
                "owner": agent.owner.as_str(),
                "channel_reuse_cleanup_execution": {"$exists": false},
                "owned_workspace_cleanup_admission_v1": {"$exists": false},
            };
            if *name != "worktrees" {
                filter = query(filter);
            }
            if *name == "sandboxes" {
                filter.insert("ledger_maintenance", doc! {"$exists": false});
            }
            assert_eq!(update.get_document("q").unwrap(), &filter, "{name}");
        }
    }
}

#[tokio::test]
async fn a_start_continues_under_its_own_live_lease() {
    let agent = starting();
    let peer = storing(parents(&agent), None).await;
    let lineage = lineage(&peer, &agent).await.ok().unwrap();
    let good = publication(&agent, opened(AgentStatus::Starting, AgentStatus::Ready));
    // This source is its own. Layer 2 then refuses the incomplete publication.
    let judged = domain(lineage.require(&agent, &good, AT));
    assert_ne!(judged, unavailable());
    let changes: [(&str, fn(&mut AgentWorkMutation)); 7] = [
        ("holder", |m| m.holder = "other".into()),
        ("fence", |m| m.fence += 1),
        ("revision", |m| m.expected_agent_revision += 1),
        ("conversation", |m| {
            m.agent.conversation.conversation_id = Some("other".into())
        }),
        ("generation", |m| {
            m.agent.conversation.runtime_generation = Some(99)
        }),
        ("receipts", |m| {
            let receipt = serde_json::json!({
                "step": "open_conversation", "operation_id": "operation",
                "request_sha256": "a".repeat(64), "completed_at": AT,
            });
            m.agent
                .work
                .receipts
                .push(serde_json::from_value(receipt).unwrap())
        }),
        ("events", |m| m.agent_logs = vec![]),
    ];
    for (name, change) in changes {
        let mut mutation = good.clone();
        change(&mut mutation);
        let refused = domain(lineage.require(&agent, &mutation, AT));
        assert_eq!(refused, unavailable(), "{name}");
    }
    // The lease ends in the year 2100, and an unreadable time proves nothing.
    for now in ["2100-01-01T00:00:00Z", "not a time"] {
        let refused = domain(lineage.require(&agent, &good, now));
        assert_eq!(refused, unavailable(), "{now}");
    }
}

/// The row of an Agent with a retired witness of these three parents.
async fn retired(agent: &Agent) -> Document {
    let peer = storing(parents(agent), None).await;
    let proof = lineage(&peer, agent).await.ok().unwrap().proof().unwrap();
    let mutation = publication(agent, opened(AgentStatus::Starting, AgentStatus::Ready));
    let operation = identity(&mutation, &proof).ok().unwrap();
    let mut witness = Witness::new(agent, &mutation, proof, operation)
        .ok()
        .unwrap();
    witness.state = State::Retired;
    doc! {FIELD: witness.document().ok().unwrap()}
}

pub(super) fn gate(name: GateName, agent: &Agent) -> Document {
    serialize_to_document(&GateRecord {
        name,
        format_version: 1,
        revision: 7,
        admission_fence: 0,
        policy: Policy {
            enabled: true,
            agents: vec![agent.id.as_str().into()],
            owners: vec![],
            cohort_seed: String::new(),
            basis_points: 0,
        },
        slots: vec![],
    })
    .unwrap()
}

/// Ask for a replacement against these Workspace, Worktree and gate rows.
async fn replaced(
    agent: &Agent,
    row: &Document,
    parent: &Sandbox,
    adoption: bool,
    rows: [Option<Document>; 2],
    gates: Vec<Document>,
) -> (Result<bool, TransactionLogError>, Vec<Document>) {
    let peer = Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        let rows = match collection {
            "workspaces" => rows[0].iter().cloned().collect(),
            "worktrees" => rows[1].iter().cloned().collect(),
            _ => {
                let id = command.get_document("filter").unwrap().get_str("_id").ok();
                let asked = |gate: &&Document| gate.get_str("_id").ok() == id;
                gates.iter().filter(asked).cloned().collect()
            }
        };
        found(command, rows)
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let store = peer.store();
    let answer = fence_replacement(&store, row, agent, parent, adoption, &mut session).await;
    (answer, peer.sent())
}

#[tokio::test]
async fn a_retired_witness_is_replaced_only_behind_both_gates() {
    let agent = starting();
    let row = retired(&agent).await;
    let [_, workspace, tree] = parents(&agent);
    let names = [GateName::CapacityRecovery, GateName::Segments];
    let both = names.map(|name| gate(name, &agent)).to_vec();
    for (gates, answer, commands) in [
        (both.clone(), true, 6),
        (both[..1].to_vec(), false, 5),
        (both[1..].to_vec(), false, 3),
        (vec![], false, 3),
    ] {
        let rows = [workspace.clone(), tree.clone()];
        let (replaced, sent) = replaced(&agent, &row, &sandbox(), true, rows, gates).await;
        assert_eq!(replaced.ok().unwrap(), answer);
        assert_eq!(sent.len(), commands);
        assert_eq!(sent[0].get_str("find").unwrap(), "workspaces");
        assert_eq!(sent[1].get_str("find").unwrap(), "worktrees");
        for command in &sent {
            assert_eq!(command.get("lsid"), sent[0].get("lsid"));
        }
        if answer {
            for (pair, gate) in sent[2..].chunks(2).zip(&both) {
                let id = gate.get_str("_id").unwrap();
                let read = pair[0].get_document("filter").unwrap();
                assert_eq!(read.get_str("_id").unwrap(), id);
                let written = pair[1].get_array("updates").unwrap()[0].as_document();
                let written = written.unwrap().get_document("q").unwrap();
                assert_eq!(written.get_str("_id").unwrap(), id);
            }
        }
    }

    // Without a pending step or a witness there is nothing to replace, and nothing is read.
    let mut stopping = agent.clone();
    stopping.status = AgentStatus::Stopping;
    let none = || [None, None];
    for (agent, row, adoption, answer) in [
        (&stopping, &row, true, true),
        (&agent, &doc! {}, true, true),
        (&agent, &row, false, false),
    ] {
        let (replaced, sent) = replaced(agent, row, &sandbox(), adoption, none(), vec![]).await;
        assert_eq!(replaced.ok().unwrap(), answer);
        assert!(sent.is_empty());
    }
    let damaged = doc! {FIELD: "damaged"};
    let (refused, sent) = replaced(&agent, &damaged, &sandbox(), true, none(), vec![]).await;
    match refused {
        Err(TransactionLogError::Domain(error)) => assert_eq!(error, unavailable()),
        _ => panic!("a damaged witness decides nothing"),
    }
    assert!(sent.is_empty());
}

#[tokio::test]
async fn a_lineage_is_retained_only_with_every_parent_unchanged() {
    assert_eq!(stored_rows(Some(1), Some(2)), Some((1, 2)));
    assert_eq!(stored_rows::<u8, u8>(Some(1), None), None);
    assert_eq!(stored_rows::<u8, u8>(None, Some(2)), None);
    assert_eq!(stored_rows::<u8, u8>(None, None), None);

    let agent = starting();
    let row = retired(&agent).await;
    let [_, workspace_row, tree_row] = parents(&agent);
    let mut moved_sandbox = sandbox();
    moved_sandbox.revision += 1;
    let mut moved_workspace = workspace();
    moved_workspace.revision += 1;
    let mut moved_tree = worktree(&agent);
    moved_tree.revision += 1;
    let moved_workspace = Some(workspace_document(&moved_workspace).unwrap());
    let moved_tree = Some(worktree_document(&moved_tree).unwrap());
    for (parent, workspace, tree) in [
        (moved_sandbox, workspace_row.clone(), tree_row.clone()),
        (sandbox(), moved_workspace, tree_row.clone()),
        (sandbox(), workspace_row.clone(), moved_tree),
        (sandbox(), None, tree_row.clone()),
        (sandbox(), workspace_row.clone(), None),
    ] {
        let gates = [GateName::CapacityRecovery, GateName::Segments]
            .map(|name| gate(name, &agent))
            .to_vec();
        let rows = [workspace, tree];
        let (replaced, sent) = replaced(&agent, &row, &parent, true, rows, gates).await;
        assert!(!replaced.ok().unwrap());
        // No gate is read or written for another lineage.
        assert_eq!(sent.len(), 2);
    }
}
