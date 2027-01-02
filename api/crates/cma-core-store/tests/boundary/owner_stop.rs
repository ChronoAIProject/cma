//! The settlement of an acknowledged Stop, with real rows, replies and log entries.
use super::{
    agent_startup_projection::AgentRows,
    control_parents::{rows, READERS},
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    publication_history::{stopping, stored},
    startup_open_codec,
    stop_evidence::{parts, reply, Receipt},
};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_control_attempt::{Body, BodyError, Completion},
    agent_control_lineage::snapshot::{load_control_snapshot, LineageReaders},
    agent_log_codec::log_document,
    agent_log_segments::{
        read_observation::ReadPort, transaction_scope::TransactionScope, TransactionLogError,
    },
    agent_log_storage::INTEGRITY_FIELD,
    agent_stop_evidence::{OwnerStopAcknowledgement, OWNER_STOP_ACKNOWLEDGEMENT},
    agent_worker_transaction::owner_stop::{rules::*, *},
    guarded::{
        lifecycle_admission_filter, FenceCheck, GuardedWriteError, PreemptionOutcome,
        TransitionOutcome,
    },
    sandbox_storage::{
        agent_records::{agent_document, agent_replacement_fields},
        event_append::EventAppendError,
    },
    sandbox_transactions::stop_settlement::StopWriteOverflow,
    work_publication::for_collection,
    worktrees::worktree_document,
    DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::{AgentId, SandboxId},
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{
            AgentControlTarget, AgentWorkMutation, AgentWorkPublicationLineage,
            AgentWorkPublicationParents, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentStopReason, Sandbox, SandboxEvent,
        SandboxEventKind, WorktreeStatus,
    },
};
use mongodb::{
    bson::{doc, serialize_to_bson, Bson, Document, Timestamp},
    error::Error,
    ClientSession,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const AT: &str = "2026-12-31T00:01:00Z";
/// Every write of a Stop whose reply stays and whose Worktree was still being created.
const WRITES: [&str; 8] = [
    "update agents",
    "insert agent_log",
    "insert fences",
    "update worktrees",
    "update workspaces",
    "update sandboxes",
    "update worktrees",
    "insert sandbox_events",
];
const REASONS: [AgentStopReason; 6] = [
    AgentStopReason::Owner,
    AgentStopReason::Operator,
    AgentStopReason::RuntimeLost,
    AgentStopReason::SandboxRetired,
    AgentStopReason::BindingRetired,
    AgentStopReason::Failed,
];

/// A stopping Agent on a live runtime, its log, and the reply of that runtime to this Stop.
struct Fixture {
    agent: Agent,
    lease: ActiveOpLease,
    receipt: Receipt,
    parents: AgentWorkPublicationParents,
    sandbox: Sandbox,
    history: Vec<AgentLogEntry>,
}

fn fixture(reason: AgentStopReason) -> Fixture {
    let sandbox = startup_open_codec::claim().sandbox;
    let runtime = sandbox.runtime.as_ref().unwrap();
    let generation = runtime.provision_generation.unwrap();
    let (mut agent, log) = stopping();
    agent.requested_stop_reason = Some(reason);
    agent.conversation.conversation_id = Some("conversation".into());
    agent.conversation.runtime_generation = Some(generation);
    let opened = AgentLogEntry {
        kind: AgentLogKind::ConversationOpened {
            conversation_id: "conversation".into(),
            runtime_generation: generation,
        },
        ..log[1].clone()
    };
    let lease = agent.operation_lease().unwrap().clone();
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("stop_agent")
        .to_string();
    let mut receipt = reply(&agent, lease.originating_fence(), lease.op_fence, &effect);
    if let Receipt::Stop { provenance, .. } = &mut receipt {
        let home = sandbox.lifecycle.home.as_ref().unwrap();
        provenance.runtime.generation = generation;
        provenance.runtime.boot_id = runtime.boot_id.clone().unwrap();
        provenance.runtime.home_identity = home.attachment().unwrap().identity().unwrap();
    }
    let parents = AgentWorkPublicationParents {
        sandbox_revision: sandbox.revision,
        workspace_revision: 1,
        worktree_revision: 1,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    Fixture {
        history: vec![log[0].clone(), opened],
        agent,
        lease,
        receipt,
        parents,
        sandbox,
    }
}

impl Fixture {
    fn admitted_at<'a>(
        &'a self,
        at: &'a str,
    ) -> Result<AdmittedStop<'a, Receipt>, SandboxStoreError> {
        AcknowledgedStop {
            agent: &self.agent,
            lease: &self.lease,
            receipt: &self.receipt,
            parts,
            parents: &self.parents,
            completed_at: at,
        }
        .admitted()
    }

    /// The row of the Agent with its lease and the proof of its log.
    fn row(&self) -> Document {
        let mut row = agent_document(&self.agent).unwrap();
        row.extend(stored(&self.agent, &self.history));
        row
    }

    /// The four rows of the lineage in the order of their reads.
    fn lineage(&self) -> [Document; 4] {
        let [_, worktree, workspace, sandbox] = rows(&self.agent, &self.sandbox);
        [Some(self.row()), worktree, workspace, sandbox].map(Option::unwrap)
    }
}

pub(super) const LINEAGE: LineageReaders = LineageReaders {
    agent: <AgentRows as ReadPort>::read_agent,
    sandbox: READERS.sandbox,
};

/// Insert one row for an effect of the application in the caller's transaction.
pub(super) fn insert<'a>(
    store: &HistoryLog,
    rows: &str,
    row: Document,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), Error>> {
    let database = store.base.client.database("peer_fixture");
    let rows = database.collection::<Document>(rows);
    Box::pin(async move {
        rows.insert_one(row)
            .session(session)
            .await
            .map(|_inserted| ())
    })
}

pub(super) fn settle_budget<'a>(
    store: &'a HistoryLog,
    current: &'a Agent,
    at: &'a str,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    let written = insert(
        store,
        "budgets",
        doc! {"_id": current.id.as_str(), "at": at},
        session,
    );
    Box::pin(async { written.await.map_err(TransactionLogError::Driver) })
}

pub(super) fn append_event<'a>(
    store: &'a HistoryLog,
    (sandbox, at): (&'a SandboxId, &'a str),
    kind: SandboxEventKind,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<SandboxEvent, EventAppendError>> {
    let event = SandboxEvent {
        sandbox_id: sandbox.clone(),
        seq: 7,
        appended_at: at.into(),
        kind,
    };
    let row = doc! {"event": serialize_to_bson(&event).unwrap()};
    let written = insert(store, "sandbox_events", row, session);
    Box::pin(async {
        written
            .await
            .map(|()| event)
            .map_err(EventAppendError::Driver)
    })
}

pub(super) fn fence_effect<'a>(
    store: &'a HistoryLog,
    agent: &'a AgentId,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), BodyError>> {
    let written = insert(store, "fences", doc! {"_id": agent.as_str()}, session);
    Box::pin(async { written.await.map_err(BodyError::Fence) })
}

pub(super) const STEPS: SettlementSteps<HistoryLog> = SettlementSteps {
    readers: LINEAGE,
    settle_budget,
    append_event,
    fence_effect,
};

fn step(command: &Document) -> String {
    let (name, rows) = command.iter().next().unwrap();
    format!("{name} {}", rows.as_str().unwrap_or_default())
}

pub(super) fn steps(sent: &[Document]) -> Vec<String> {
    sent.iter().map(step).collect()
}

/// The answer of the test to one command: its name, how many came before it, and the reply.
pub(super) type Own = Option<(&'static str, usize, Document)>;

/// A peer with this lineage and the last entry of this log.
async fn peer(fixture: &Fixture, lineage: [Document; 4], own: Own) -> Peer {
    let tail = log_document(fixture.history.last().unwrap()).unwrap();
    lineage_peer(lineage, tail, own).await
}

/// A peer with this lineage and this last entry that answers one command by itself.
pub(super) async fn lineage_peer(lineage: [Document; 4], tail: Document, own: Own) -> Peer {
    let seen = AtomicUsize::new(0);
    Peer::start(move |command| {
        let name = step(command);
        if let Some((own, before, answer)) = &own {
            if *own == name && seen.fetch_add(1, Ordering::SeqCst) == *before {
                return Some(answer.clone());
            }
        }
        let row = match name.as_str() {
            "find agents" => Some(&lineage[0]),
            "find worktrees" => Some(&lineage[1]),
            "find workspaces" => Some(&lineage[2]),
            "find sandboxes" => Some(&lineage[3]),
            "find agent_log" => {
                let filter = command.get_document("filter").unwrap();
                filter.get_str("_id").is_ok().then_some(&tail)
            }
            _ => return None,
        };
        found(command, row.cloned().into_iter().collect())
    })
    .await
}

type Settled = Result<Body<TransitionOutcome, SettledStop>, BodyError>;

/// Settle this Stop on these rows, and name every write in its order.
async fn settle(fixture: &Fixture, lineage: [Document; 4], own: Own) -> (Settled, Vec<Document>) {
    let peer = peer(fixture, lineage, own).await;
    let log = HistoryLog::new(&peer, Ok(vec![]));
    let core = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let stop = fixture.admitted_at(AT).unwrap();
    let settled = stop.settle((log.logs(), &core), &STEPS, scope).await;
    let mut sent = peer.sent();
    sent.retain(|command| {
        let name = command.keys().next().unwrap();
        matches!(name.as_str(), "insert" | "update")
    });
    assert!(log.scans().is_empty(), "the proved log is not scanned");
    (settled, sent)
}

/// The filter and the change of the one update of a command.
pub(super) fn update(command: &Document) -> (&Document, &Document) {
    let update = &command.get_array("updates").unwrap()[0];
    let update = update.as_document().unwrap();
    (
        update.get_document("q").unwrap(),
        update.get_document("u").unwrap(),
    )
}

pub(super) fn inserted(command: &Document) -> &Document {
    let rows = command.get_array("documents").unwrap();
    assert_eq!(rows.len(), 1);
    rows[0].as_document().unwrap()
}

pub(super) fn missed() -> Document {
    doc! {"ok": 1, "n": 0, "nModified": 0}
}

pub(super) fn refused(text: &str) -> Document {
    doc! {"ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": text}
}

pub(super) fn conflict<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Conflict))
}

/// The stopped Agent as the settlement writes it.
fn stopped(fixture: &Fixture) -> Agent {
    let mut agent = fixture.agent.clone();
    agent.status = AgentStatus::Stopped;
    agent.stop_reason = agent.requested_stop_reason.take();
    agent.stopped_at = Some(AT.into());
    agent.updated_at = AT.into();
    agent.work.settle(AT.into());
    agent.hydrate_operation_fence(3);
    agent.revision = 6;
    agent.conversation.last_seq = 3;
    agent
}

#[test]
fn only_an_acknowledged_stop_is_settled() {
    for (index, reason) in REASONS.into_iter().enumerate() {
        // A new reason has to be named here and in the table.
        let position = match reason {
            AgentStopReason::Owner => 0,
            AgentStopReason::Operator => 1,
            AgentStopReason::RuntimeLost => 2,
            AgentStopReason::SandboxRetired => 3,
            AgentStopReason::BindingRetired => 4,
            AgentStopReason::Failed => 5,
        };
        assert_eq!(position, index);
        let settles = matches!(index, 0 | 4);
        let fixture = fixture(reason);
        assert_eq!(fixture.admitted_at(AT).is_ok(), settles, "{index}");
        assert_eq!(conflict(fixture.admitted_at(AT)), !settles, "{index}");
    }
    let changes: [fn(&mut Fixture); 11] = [
        |stop| stop.agent.requested_stop_reason = None,
        |stop| stop.agent.status = AgentStatus::Stopped,
        |stop| stop.agent.conversation.active_turn = Some(1),
        |stop| stop.lease.op_kind = MajorOpKind::RestartAgent,
        |stop| stop.lease.phase = OpExecPhase::FencingRollback,
        |stop| stop.lease.op_fence = 4,
        |stop| {
            stop.parents.lineage = AgentWorkPublicationLineage::Rejected {
                workspace_foreign: false,
            }
        },
        |stop| stop.receipt = Receipt::Restart {},
        |stop| response(stop).authority_fence += 1,
        |stop| response(stop).receipt.live_processes = 1,
        |stop| response(stop).receipt.rt_op_id.push('x'),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut stop = fixture(AgentStopReason::Owner);
        change(&mut stop);
        assert!(conflict(stop.admitted_at(AT)), "{index}");
    }
    assert!(conflict(
        fixture(AgentStopReason::Owner).admitted_at("today")
    ));
}

fn response(stop: &mut Fixture) -> &mut layer3_adapter::wire::v4::StopAgentResponse {
    match &mut stop.receipt {
        Receipt::Stop { response, .. } => response,
        Receipt::Restart {} => panic!("the fixture is a Stop"),
    }
}

#[tokio::test]
async fn a_stop_ends_its_agent_its_log_and_its_worktree_together() {
    for (reason, conversation, keeps) in [
        (AgentStopReason::Owner, true, true),
        (AgentStopReason::Owner, false, false),
        (AgentStopReason::BindingRetired, true, false),
    ] {
        let mut fixture = fixture(reason.clone());
        if !conversation {
            fixture.agent.conversation.conversation_id = None;
            fixture.agent.conversation.runtime_generation = None;
            fixture.history[1] = stopping().1[1].clone();
        }
        assert_eq!(
            keeps_stop_reply(
                fixture.agent.conversation.conversation_id.as_deref(),
                reason.as_str(),
                "owner",
            ),
            keeps
        );
        let (settled, sent) = settle(&fixture, fixture.lineage(), None).await;
        let Ok(Body::Write(settled)) = settled else {
            panic!("the Stop is not settled");
        };
        let mut expected = WRITES.to_vec();
        if !keeps {
            expected.insert(6, "update agents");
        }
        assert_eq!(steps(&sent), expected);
        let agent = stopped(&fixture);
        assert!(settled.agent == agent);
        let operation = doc! {
            "operation_id": "operation", "op_fence": 3_i64, "observation_generation": 6_i64,
        };
        assert_eq!(settled.operation, operation);
        assert_eq!(settled.finality, record_bson(&fixture.receipt).unwrap());

        let (filter, change) = update(&sent[0]);
        let mut predicate = settlement_predicate(&fixture.agent, &fixture.lease).unwrap();
        predicate.extend(doc! {"last_seq": 2_i64, "record.conversation.last_seq": 2_i64});
        let named = lifecycle_admission_filter("agt_fixture", Some(3), "stopping", predicate);
        let mut named = named.unwrap();
        named.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        let peer = Peer::start(|_| None).await;
        let log = HistoryLog::new(&peer, Ok(vec![]));
        assert_eq!(filter, &for_collection(&log.base.agents, named).unwrap());
        let mut fields = change.get_document("$set").unwrap().clone();
        let proof = fields.remove(INTEGRITY_FIELD).unwrap();
        let proof = proof.as_document().unwrap();
        assert_eq!(proof.get_i64("head_seq").unwrap(), 3);
        assert_eq!(proof.get_i64("bound_agent_revision").unwrap(), 6);
        let mut own = agent_replacement_fields(&agent).unwrap();
        own.insert("last_seq", 3_i64);
        own.insert("agent_settled_operation", &operation);
        own.insert("agent_stop_finality", &settled.finality);
        if keeps {
            let reply = OwnerStopAcknowledgement::from_effect(
                &fixture.agent,
                &fixture.lease,
                &fixture.receipt,
                parts,
                AT.into(),
            );
            own.extend(reply.unwrap().settlement_fields().unwrap());
        }
        for (field, value) in &own {
            assert_eq!(fields.get(field), Some(value), "{field}");
        }
        assert_eq!(fields.len(), own.len());

        let entry = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq: 3,
            appended_at: AT.into(),
            kind: AgentLogKind::Stopped {
                reason: reason.as_str().into(),
            },
        };
        assert_eq!(inserted(&sent[1]), &log_document(&entry).unwrap());
        assert_eq!(inserted(&sent[2]).get_str("_id").unwrap(), "agt_fixture");
        if !keeps {
            // An older reply must not outlive the Stop that replaces it.
            let (filter, change) = update(&sent[6]);
            assert_eq!(change, &doc! {"$unset": {(OWNER_STOP_ACKNOWLEDGEMENT): ""}});
            let conditions = filter.get_array("$and").unwrap();
            let own = doc! {"revision": 6_i64, "agent_settled_operation": &operation};
            assert!(conditions.contains(&Bson::Document(own)), "{filter}");
        }
        let (_, change) = update(&sent[sent.len() - 2]);
        let fields = change.get_document("$set").unwrap();
        assert_eq!(fields.get_str("status").unwrap(), "failed");
        let event = inserted(&sent[sent.len() - 1]);
        let expected = SandboxEvent {
            sandbox_id: agent.sandbox_id.clone(),
            seq: 7,
            appended_at: AT.into(),
            kind: SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from: AgentStatus::Stopping,
                to: AgentStatus::Stopped,
            },
        };
        assert_eq!(
            event.get("event"),
            Some(&serialize_to_bson(&expected).unwrap())
        );
    }
}

#[tokio::test]
async fn a_lineage_that_no_longer_answers_is_not_written() {
    let fixture = fixture(AgentStopReason::Owner);
    let with = |change: &dyn Fn(&mut Fixture)| {
        let mut other = Fixture {
            agent: fixture.agent.clone(),
            lease: fixture.lease.clone(),
            receipt: fixture.receipt.clone(),
            parents: fixture.parents,
            sandbox: fixture.sandbox.clone(),
            history: fixture.history.clone(),
        };
        change(&mut other);
        other.lineage()
    };
    let fence = |fence: u64| {
        with(&|other| {
            let mut lease = other.lease.clone();
            lease.op_fence = fence;
            other.agent.hydrate_operation_lease(Some(lease));
        })
    };
    let mut worktree = fixture.lineage();
    let mut changed = startup_open_codec::claim().worktree;
    changed.revision = 2;
    worktree[1] = worktree_document(&changed).unwrap();
    for (name, lineage, outcome) in [
        ("fence", fence(4), TransitionOutcome::StaleFence),
        (
            "agent",
            with(&|other| other.agent.updated_at = AT.into()),
            TransitionOutcome::Superseded,
        ),
        (
            "sandbox",
            with(&|other| other.sandbox.revision += 1),
            TransitionOutcome::Superseded,
        ),
        (
            "runtime",
            with(&|other| {
                let runtime = other.sandbox.runtime.as_mut().unwrap();
                runtime.boot_id = Some("f".repeat(32));
            }),
            TransitionOutcome::Superseded,
        ),
        ("worktree", worktree, TransitionOutcome::Superseded),
    ] {
        let (settled, sent) = settle(&fixture, lineage, None).await;
        match settled {
            Ok(Body::Unchanged(answer)) => assert_eq!(answer, outcome, "{name}"),
            Ok(Body::Write(_)) => panic!("{name}: the Stop is settled"),
            Err(_) => panic!("{name}: the Stop has failed"),
        }
        assert!(sent.is_empty(), "{name}");
    }
    // The row that the write would select has gone.
    let none = doc! {"ok": 1, "cursor": {
        "id": 0_i64, "ns": "peer_fixture.agents", "firstBatch": [],
    }};
    let own = Some(("find agents", 2, none));
    let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
    assert!(matches!(
        settled,
        Ok(Body::Unchanged(TransitionOutcome::Superseded))
    ));
    assert!(sent.is_empty());
}

#[tokio::test]
async fn a_lost_or_failed_write_ends_the_settlement_at_its_place() {
    let fixture = fixture(AgentStopReason::Owner);
    let before = |index: usize| {
        let earlier = &WRITES[..index];
        earlier
            .iter()
            .filter(|name| **name == WRITES[index])
            .count()
    };
    for index in [0, 3, 4, 5, 6] {
        let own = Some((WRITES[index], before(index), missed()));
        let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
        // A parent that changed is a conflict. A lost Agent or Worktree supersedes the Stop.
        let parent = matches!(index, 3..=5);
        match settled {
            Ok(Body::Unchanged(TransitionOutcome::Superseded)) => assert!(!parent, "{index}"),
            Err(BodyError::Domain(SandboxStoreError::Conflict)) => assert!(parent, "{index}"),
            _ => panic!("{index}: another answer"),
        }
        assert_eq!(steps(&sent), WRITES[..=index], "{index}");
    }
    for index in 0..WRITES.len() {
        let own = Some((WRITES[index], before(index), refused("no write")));
        let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
        let (error, fence) = match settled {
            Err(BodyError::Driver(error)) => (error, false),
            Err(BodyError::Fence(error)) => (error, true),
            _ => panic!("{index}: the driver error is lost"),
        };
        assert_eq!(fence, index == 2, "{index}");
        assert!(error.to_string().contains("no write"), "{index}: {error}");
        assert_eq!(steps(&sent), WRITES[..=index], "{index}");
    }
    // The old reply is removed only from the Agent that this Stop has written.
    let retired = self::fixture(AgentStopReason::BindingRetired);
    let own = Some(("update agents", 1, missed()));
    let (settled, sent) = settle(&retired, retired.lineage(), own).await;
    assert!(matches!(
        settled,
        Ok(Body::Unchanged(TransitionOutcome::Superseded))
    ));
    assert_eq!(sent.len(), 7);
}

#[tokio::test]
async fn only_an_unfinished_worktree_fails_with_its_stop() {
    let fixture = fixture(AgentStopReason::Owner);
    for (index, status) in [
        WorktreeStatus::Creating,
        WorktreeStatus::Ready,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
        WorktreeStatus::Removed,
    ]
    .into_iter()
    .enumerate()
    {
        let position = match status {
            WorktreeStatus::Creating => 0,
            WorktreeStatus::Ready => 1,
            WorktreeStatus::Failed => 2,
            WorktreeStatus::Removing => 3,
            WorktreeStatus::Removed => 4,
        };
        assert_eq!(position, index);
        let peer = peer(&fixture, fixture.lineage(), None).await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let mut session = peer.client.start_session().await.unwrap();
        let target = AgentControlTarget::from(&fixture.agent);
        let read = load_control_snapshot(&core, LINEAGE, &target, &mut session, false).await;
        let mut snapshot = read.unwrap();
        snapshot.worktree.status = status;
        peer.sent();
        let source = (&log, &core);
        let answer =
            finish_stop_companions(source, append_event, &mut session, &snapshot, AT).await;
        assert!(matches!(answer, Ok(TransitionOutcome::Applied)));
        let mut sent = peer.sent();
        sent.retain(|command| !command.contains_key("find"));
        let expected = &WRITES[if index == 0 { 6 } else { 7 }..];
        assert_eq!(steps(&sent), expected, "{status:?}");
    }
    // Another owner has taken the Worktree, so no event is written.
    let mut lineage = fixture.lineage();
    let mut removed = startup_open_codec::claim().worktree;
    removed.status = WorktreeStatus::Removed;
    let peer = peer(&fixture, lineage.clone(), None).await;
    let core = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let target = AgentControlTarget::from(&fixture.agent);
    let read = load_control_snapshot(&core, LINEAGE, &target, &mut session, false).await;
    let snapshot = read.unwrap();
    lineage[1] = worktree_document(&removed).unwrap();
    let peer = self::peer(&fixture, lineage, None).await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let mut session = peer.client.start_session().await.unwrap();
    let source = (&log, &core);
    let answer = finish_stop_companions(source, append_event, &mut session, &snapshot, AT).await;
    assert!(matches!(answer, Ok(TransitionOutcome::Superseded)));
    assert!(peer.sent().iter().all(|sent| sent.contains_key("find")));
}

#[tokio::test]
async fn an_unknown_commit_is_applied_only_with_its_stopped_agent() {
    let fixture = fixture(AgentStopReason::Owner);
    let agent = stopped(&fixture);
    let operation = doc! {
        "operation_id": "operation", "op_fence": 3_i64, "observation_generation": 6_i64,
    };
    let finality = record_bson(&fixture.receipt).unwrap();
    let write = || SettledStop {
        operation: operation.clone(),
        finality: finality.clone(),
        agent: agent.clone(),
    };
    let unknown = |time: Option<u32>| Completion::Unknown {
        write: write(),
        error: super::store_errors::driver_error("no answer"),
        operation_time: time.map(|time| Timestamp { time, increment: 1 }),
    };
    let mut row = agent_document(&agent).unwrap();
    row.insert("op_lease", record_bson(&fixture.lease).unwrap());
    row.insert("agent_settled_operation", &operation);
    let mut later = agent.clone();
    later.revision = 7;
    let mut other = agent_document(&later).unwrap();
    other.insert("op_lease", record_bson(&fixture.lease).unwrap());
    other.insert("agent_settled_operation", &operation);
    let unconfirmed = "Stop settlement has no exact durable acknowledgement";
    type Expected = Result<TransitionOutcome, &'static str>;
    let cases: Vec<(Completion<_, _>, Option<Document>, Expected, usize)> = vec![
        (
            Completion::Unchanged(TransitionOutcome::StaleFence),
            None,
            Ok(TransitionOutcome::StaleFence),
            0,
        ),
        (
            Completion::Unchanged(TransitionOutcome::Superseded),
            None,
            Ok(TransitionOutcome::Superseded),
            0,
        ),
        (
            Completion::Committed(write()),
            None,
            Ok(TransitionOutcome::Applied),
            0,
        ),
        (unknown(None), Some(row.clone()), Err("no answer"), 0),
        (
            unknown(Some(9)),
            Some(row),
            Ok(TransitionOutcome::Applied),
            1,
        ),
        (unknown(Some(9)), Some(other), Err(unconfirmed), 1),
        (unknown(Some(9)), None, Err(unconfirmed), 1),
    ];
    for (index, (completion, row, expected, reads)) in cases.into_iter().enumerate() {
        let peer = Peer::start(move |command| {
            command.get_str("find").ok()?;
            found(command, row.clone().into_iter().collect())
        })
        .await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let stop = fixture.admitted_at(AT).unwrap();
        let answer = stop.finish((log.logs(), &core), LINEAGE, completion).await;
        match (answer, expected) {
            (Ok(answer), Ok(expected)) => assert_eq!(answer, expected, "{index}"),
            (Err(SandboxStoreError::Unavailable(detail)), Err(expected)) => {
                assert!(detail.contains(expected), "{index}: {detail}");
            }
            _ => panic!("{index}: another answer"),
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), reads, "{index}");
        for command in sent {
            let filter = doc! {
                "_id": "agt_fixture", "owner": "owner", "sandbox_id": "sbx_lifecycle",
                "workspace_id": "wks_fixture", "worktree_id": "wkt_fixture",
                "agent_settled_operation": &operation, "agent_stop_finality": &finality,
            };
            assert_eq!(command.get_document("filter").unwrap(), &filter);
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "majority");
            let after = concern.get_timestamp("afterClusterTime").unwrap();
            assert!(after.time == 9 && after.increment == 1);
        }
    }
    let peer = Peer::start(|command| {
        command.get_str("find").ok()?;
        Some(refused("no read"))
    })
    .await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let stop = fixture.admitted_at(AT).unwrap();
    let answer = stop
        .finish((log.logs(), &core), LINEAGE, unknown(Some(9)))
        .await;
    let Err(SandboxStoreError::Unavailable(detail)) = answer else {
        panic!("a failed read is not reported");
    };
    assert!(detail.contains("no read"), "{detail}");
}

/// Publish this one entry for a stopping Agent.
fn publication(agent: &Agent, log: AgentLogKind) -> AgentWorkMutation {
    AgentWorkMutation {
        expected_agent_revision: agent.revision,
        holder: "member".into(),
        fence: 3,
        agent: agent.clone(),
        worktree: None,
        appended_at: AT.into(),
        sandbox_event: None,
        agent_logs: vec![log],
    }
}

#[tokio::test]
async fn an_interrupted_turn_needs_its_parents_and_the_reply_of_its_stop() {
    let fixture = fixture(AgentStopReason::Owner);
    let reply = OwnerStopAcknowledgement::from_effect(
        &fixture.agent,
        &fixture.lease,
        &fixture.receipt,
        parts,
        AT.into(),
    );
    let mut answered = reply.unwrap().settlement_fields().unwrap();
    answered.insert("op_lease", record_bson(&fixture.lease).unwrap());
    let mut damaged = answered.clone();
    damaged.insert(OWNER_STOP_ACKNOWLEDGEMENT, 7);
    let silent = doc! {"op_lease": record_bson(&fixture.lease).unwrap()};
    let interrupted = || AgentLogKind::TurnInterrupted { turn_sequence: 1 };
    let stopped = || AgentLogKind::Stopped {
        reason: "owner".into(),
    };
    for (index, (row, log, parents, own, expected)) in [
        (
            &answered,
            interrupted(),
            true,
            None,
            Some(StopBudget::Settle),
        ),
        (
            &answered,
            interrupted(),
            false,
            None,
            Some(StopBudget::Refused),
        ),
        (
            &silent,
            interrupted(),
            true,
            None,
            Some(StopBudget::Refused),
        ),
        (
            &damaged,
            interrupted(),
            true,
            None,
            Some(StopBudget::Refused),
        ),
        (&silent, stopped(), false, None, Some(StopBudget::Unchanged)),
        (&answered, interrupted(), true, Some("no budget"), None),
    ]
    .into_iter()
    .enumerate()
    {
        let peer = Peer::start(move |command| {
            command.get_str("insert").ok()?;
            own.map(refused)
        })
        .await;
        let log = {
            let store = HistoryLog::new(&peer, Ok(vec![]));
            let mutation = publication(&fixture.agent, log);
            let mut session = peer.client.start_session().await.unwrap();
            settle_interrupted(
                (&store, settle_budget),
                (row, &fixture.agent),
                &mutation,
                parents.then_some(&fixture.parents),
                parts,
                &mut session,
            )
            .await
        };
        let sent = peer.sent();
        match (log, expected) {
            (Ok(()), Some(StopBudget::Unchanged)) => assert!(sent.is_empty(), "{index}"),
            (Err(ApplyError::Domain(SandboxStoreError::Conflict)), Some(StopBudget::Refused)) => {
                assert!(sent.is_empty(), "{index}");
            }
            (Ok(()), Some(StopBudget::Settle)) => {
                assert_eq!(steps(&sent), ["insert budgets"]);
                let budget = doc! {"_id": "agt_fixture", "at": AT};
                assert_eq!(inserted(&sent[0]), &budget);
            }
            (Err(ApplyError::Driver(error)), None) => {
                assert!(error.to_string().contains("no budget"), "{error}");
            }
            _ => panic!("{index}: another answer"),
        }
    }
}

#[test]
fn a_number_beyond_the_stored_one_is_named() {
    for (overflow, field) in [
        (StopWriteOverflow::Revision, "owner Stop revision"),
        (StopWriteOverflow::OriginFence, "originating Stop fence"),
    ] {
        // A new number does not compile here until this table names it.
        match overflow {
            StopWriteOverflow::Revision | StopWriteOverflow::OriginFence => {}
        }
        assert_eq!(stop_overflow_field(overflow), field);
    }
    let Fixture {
        mut agent, lease, ..
    } = fixture(AgentStopReason::Owner);
    let predicate = settlement_predicate(&agent, &lease).unwrap();
    for (field, value) in [
        ("revision", Bson::Int64(5)),
        ("owner", "owner".into()),
        ("worktree_id", "wkt_fixture".into()),
        ("op_lease.op_id", "operation".into()),
    ] {
        assert_eq!(predicate.get(field), Some(&value), "{field}");
    }
    let named = |agent: &Agent, lease: &ActiveOpLease| {
        let Err(GuardedWriteError::Invalid(detail)) = settlement_predicate(agent, lease) else {
            panic!("the number is accepted");
        };
        detail
    };
    let full = i64::MAX as u64 + 1;
    // No handover makes this fence. Only a stored lease can name it.
    let mut stored = serde_json::to_value(&lease).unwrap();
    stored["admitted_fence"] = full.into();
    let admitted: ActiveOpLease = serde_json::from_value(stored).unwrap();
    assert_eq!((admitted.originating_fence(), admitted.op_fence), (full, 3));
    assert_eq!(
        named(&agent, &admitted),
        "originating Stop fence exceeds the BSON integer range"
    );
    agent.revision = full;
    assert_eq!(
        named(&agent, &lease),
        "owner Stop revision exceeds the BSON integer range"
    );
}

#[test]
fn each_answer_of_a_step_has_its_own_meaning() {
    for (revision, last, numbers) in [
        (
            5,
            2,
            StopNumbers::Next {
                revision: 6,
                entry: 3,
            },
        ),
        (u64::MAX, 2, StopNumbers::RevisionFull),
        (u64::MAX, u64::MAX, StopNumbers::RevisionFull),
        (5, u64::MAX, StopNumbers::LogFull),
    ] {
        assert_eq!(stop_numbers(revision, last), numbers);
    }
    for (check, refused) in [
        (FenceCheck::Current, None),
        (FenceCheck::StaleFence, Some(TransitionOutcome::StaleFence)),
        (FenceCheck::Superseded, Some(TransitionOutcome::Superseded)),
    ] {
        assert_eq!(stop_fence(check), refused);
    }
    for (recorded, log) in [
        (Ok(Some(())), StopLog::Written),
        (Ok(None), StopLog::Missing),
        (Err("lost"), StopLog::Superseded),
        (Err("other"), StopLog::Failed("other")),
    ] {
        assert_eq!(stop_log(recorded, |error| *error == "lost"), log);
    }
    assert!(worktree_failed(PreemptionOutcome::Applied { fence: 1 }));
    assert!(!worktree_failed(PreemptionOutcome::Superseded));
    assert!(!worktree_failed(PreemptionOutcome::StaleFence));
}
