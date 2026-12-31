//! The rollback of an unfinished Restart, with real rows, leases and replies.
use super::{
    control_parents::rows,
    history_log::HistoryLog,
    mongo_peer::{found, Peer, SERVER_TIME_MS},
    owner_stop::{
        append_event, conflict, fence_effect, inserted, lineage_peer, missed, refused, steps,
        update, Own, LINEAGE,
    },
    publication_history::{stopping, stored, OPERATIONS, STATUSES},
    restart_work::{restart_row, restarting, STOPPED},
    startup_open_codec,
    stop_evidence::{parts, reply, Receipt},
};
use cma_core_store::{
    agent_control_attempt::{Body, BodyError, Completion},
    agent_control_lineage::snapshot::{load_control_snapshot, ControlSnapshot},
    agent_control_transaction::{
        insert_renewed_lease_filter,
        restart_rollback::{reservation::plan, rules::*, *},
        ApplyError,
    },
    agent_log_segments::transaction_scope::TransactionScope,
    agent_log_storage::INTEGRITY_FIELD,
    agent_restart_dispatch::live_lease_expression,
    agent_restart_predecessor::{ACTIVE_RESTART_FIELD, FIELD as PREDECESSOR_FIELD},
    agent_stop_evidence::{
        read_rollback_stop_evidence, RESTART_ROLLBACK_STOP, ROLLBACK_STOP_FINALITY,
    },
    guarded::{lifecycle_admission_filter, TransitionOutcome},
    sandbox_storage::agent_records::{agent_document, agent_replacement_fields},
};
use cma_kit_mongo::record_bson;
use cma_operation_runner::fenced_timeout::{RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{
        AgentControlStoreError, AgentControlTarget, AgentRestartAcceptance, AgentRestartSource,
        AgentRuntimeLineage, SandboxStoreError,
    },
    Agent, AgentCleanupDebt, AgentLogEntry, AgentLogKind, AgentStatus, AgentStopReason, Sandbox,
    SandboxEvent, SandboxEventKind,
};
use layer3_adapter::wire::v4::{MutationProvenance, StopAgentResponse};
use mongodb::{
    bson::{doc, serialize_to_bson, Bson, Document, Timestamp},
    error::Error,
};

const AT: &str = "2026-12-31T00:01:00Z";
/// Every write of a settled rollback.
const WRITES: [&str; 6] = [
    "insert fences",
    "update worktrees",
    "update workspaces",
    "update sandboxes",
    "update agents",
    "insert sandbox_events",
];
const STEPS: RollbackSteps<HistoryLog> = RollbackSteps {
    readers: LINEAGE,
    append_event,
    fence_effect,
};

/// A restarting Agent whose rollback is reserved, and the reply of the runtime to its Stop.
#[derive(Clone)]
struct Fixture {
    agent: Agent,
    lease: ActiveOpLease,
    accepted: AgentRestartAcceptance,
    reservation: Document,
    receipt: Receipt,
    sandbox: Sandbox,
}

fn fixture() -> Fixture {
    let sandbox = startup_open_codec::claim().sandbox;
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let home = home.attachment().unwrap().identity().unwrap();
    let (mut agent, mut lease, mut accepted) = restarting();
    let stop = &mut accepted.source.as_mut().unwrap().stop;
    stop.runtime.generation = runtime.provision_generation.unwrap();
    stop.runtime.boot_id = runtime.boot_id.clone().unwrap();
    stop.runtime.home_identity = home;
    lease.phase = OpExecPhase::FencingRollback;
    agent.revision = 11;
    agent.conversation.last_seq = 2;
    let debt = AgentCleanupDebt::open("open-agent".into(), "0".repeat(64));
    agent.work.cleanup_debt.push(debt);
    agent.hydrate_operation_lease(Some(lease.clone()));
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(RESTART_ROLLBACK_STOP)
        .to_string();
    let mut receipt = reply(&agent, 8, 10, &effect);
    let (provenance, _) = answered(&mut receipt);
    provenance.runtime.generation = stop.runtime.generation;
    provenance.runtime.boot_id = stop.runtime.boot_id.clone();
    provenance.runtime.home_identity = stop.runtime.home_identity.clone();
    let reservation = doc! {
        "operation_id": &lease.op_id, "originating_fence": 8_i64, "write_fence": 9_i64,
        "authority_fence": 10_i64, "action_key": effect,
    };
    Fixture {
        agent,
        lease,
        accepted,
        reservation,
        receipt,
        sandbox,
    }
}

fn answered(receipt: &mut Receipt) -> (&mut MutationProvenance, &mut StopAgentResponse) {
    match receipt {
        Receipt::Stop {
            provenance,
            response,
        } => (provenance, response),
        Receipt::Restart {} => panic!("the runtime has not answered a Stop"),
    }
}

impl Fixture {
    fn source(&mut self) -> &mut AgentRestartSource {
        self.accepted.source.as_mut().unwrap()
    }

    fn admitted(&self) -> Result<AdmittedRollback<'_, Receipt>, SandboxStoreError> {
        self.admitted_at(AT)
    }

    fn admitted_at<'a>(
        &'a self,
        at: &'a str,
    ) -> Result<AdmittedRollback<'a, Receipt>, SandboxStoreError> {
        StoppedRestart {
            agent: &self.agent,
            lease: &self.lease,
            receipt: &self.receipt,
            parts,
            completed_at: at,
        }
        .admitted()
    }

    fn history(&self) -> [AgentLogEntry; 2] {
        let (_, log) = stopping();
        let conversation = &self.agent.conversation;
        let opened = AgentLogEntry {
            kind: AgentLogKind::ConversationOpened {
                conversation_id: conversation.conversation_id.clone().unwrap(),
                runtime_generation: conversation.runtime_generation.unwrap(),
            },
            ..log[1].clone()
        };
        [log[0].clone(), opened]
    }

    /// The row of the Agent with its Restart, its reservation and the proof of its log.
    fn row(&self) -> Document {
        let mut row = agent_document(&self.agent).unwrap();
        row.extend(stored(&self.agent, &self.history()));
        row.extend(restart_row(&self.lease, &self.accepted));
        row.insert(RESTART_ROLLBACK_RESERVATION, &self.reservation);
        row
    }

    /// The four rows of the lineage in the order of their reads.
    fn lineage(&self) -> [Document; 4] {
        let [_, worktree, workspace, sandbox] = rows(&self.agent, &self.sandbox);
        [Some(self.row()), worktree, workspace, sandbox].map(Option::unwrap)
    }

    /// The stopped Agent as the settlement writes it.
    fn stopped(&self) -> Agent {
        let mut agent = self.agent.clone();
        agent.status = AgentStatus::Stopped;
        agent.stop_reason = Some(AgentStopReason::Owner);
        agent.stopped_at = Some(AT.into());
        agent.updated_at = AT.into();
        agent.work.settle(AT.into());
        agent.hydrate_operation_fence(10);
        agent.work.cleanup_debt.clear();
        agent.revision = 12;
        agent
    }

    /// The operation that ends the Restart, and the proof of its Stop.
    fn proofs(&self) -> [Document; 2] {
        [
            doc! {
                "operation_id": "running-restart", "op_fence": 10_i64,
                "observation_generation": 12_i64,
            },
            doc! {
                "reservation": &self.reservation,
                "receipt": record_bson(&self.receipt).unwrap(),
                "conversation_id": "kept-conversation",
                "completed_at": AT,
            },
        ]
    }
}

type Settled = Result<Body<TransitionOutcome, SettledRollback>, BodyError>;

/// Settle this rollback on these rows, and name every write in its order.
async fn settle(fixture: &Fixture, lineage: [Document; 4], own: Own) -> (Settled, Vec<Document>) {
    let peer = lineage_peer(lineage, doc! {}, own).await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let mut session = peer.client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let rollback = fixture.admitted().unwrap();
    let settled = rollback.settle((log.logs(), &core), &STEPS, scope).await;
    let mut sent = peer.sent();
    sent.retain(|command| {
        let name = command.keys().next().unwrap();
        matches!(name.as_str(), "insert" | "update")
    });
    (settled, sent)
}

#[tokio::test]
async fn a_rollback_stops_its_agent_and_ends_its_restart_together() {
    let fixture = fixture();
    let (settled, sent) = settle(&fixture, fixture.lineage(), None).await;
    let Ok(Body::Write(settled)) = settled else {
        panic!("the rollback is not settled");
    };
    assert_eq!(steps(&sent), WRITES);
    let [operation, finality] = fixture.proofs();
    assert_eq!(settled.authority, 10);
    assert_eq!(settled.operation, operation);
    assert_eq!(settled.finality, finality);

    let (filter, change) = update(&sent[4]);
    let mut predicate = doc! {
        "revision": 11_i64, (RESTART_ROLLBACK_RESERVATION): &fixture.reservation,
    };
    let renewed = insert_renewed_lease_filter(&mut predicate, &fixture.lease).unwrap();
    predicate.insert("$expr", doc! {"$and": [live_lease_expression(), renewed]});
    let named = lifecycle_admission_filter("agt_fixture", Some(9), "restarting", predicate);
    assert_eq!(filter, &named.unwrap());
    let ended = doc! {
        "control_restart_active_v1": "", "control_restart_dispatch_v1": "",
        "agent_restart_dispatch": "", "restart_rollback_reservation": "",
        "control_restart_stream_v1": "", "control_restart_relay_predecessor": "",
    };
    assert_eq!(change.get_document("$unset").unwrap(), &ended);
    assert_eq!(change.len(), 2);

    let agent = fixture.stopped();
    let mut fields = change.get_document("$set").unwrap().clone();
    let proof = fields.remove(INTEGRITY_FIELD).unwrap();
    let proof = proof.as_document().unwrap();
    assert_eq!(proof.get_i64("head_seq").unwrap(), 2);
    assert_eq!(proof.get_i64("bound_agent_revision").unwrap(), 12);
    let mut own = agent_replacement_fields(&agent).unwrap();
    own.insert("agent_settled_operation", &operation);
    own.insert(ROLLBACK_STOP_FINALITY, &finality);
    own.insert("op_lease.op_fence", 10_i64);
    own.insert("op_lease.admitted_fence", 8_i64);
    for (field, value) in &own {
        assert_eq!(fields.get(field), Some(value), "{field}");
    }
    assert_eq!(fields.len(), own.len());

    let event = SandboxEvent {
        sandbox_id: agent.sandbox_id.clone(),
        seq: 7,
        appended_at: AT.into(),
        kind: SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Restarting,
            to: AgentStatus::Stopped,
        },
    };
    let written = inserted(&sent[5]).get("event");
    assert_eq!(written, Some(&serialize_to_bson(&event).unwrap()));

    // The next control finds the Stop of this rollback in the written row.
    let mut lease = record_bson(&fixture.lease).unwrap();
    let held = lease.as_document_mut().unwrap();
    held.insert("op_fence", 10_i64);
    let row = doc! {
        "op_lease": lease, "agent_settled_operation": operation,
        (ROLLBACK_STOP_FINALITY): finality,
    };
    let kept = read_rollback_stop_evidence::<Receipt>(&row, &agent, parts).unwrap();
    let (stop, receipt) = kept.expect("the row keeps no Stop");
    assert_eq!(stop.operation_id, "running-restart");
    assert_eq!(stop.completed_at, AT);
    assert_eq!(receipt, fixture.receipt);
}

#[test]
fn only_the_reply_to_a_reserved_rollback_is_settled() {
    let fixture = fixture();
    assert!(fixture.admitted().is_ok());
    for operation in OPERATIONS {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let mut other = fixture.clone();
            other.lease.op_kind = operation;
            other.lease.phase = phase;
            let expected =
                operation == MajorOpKind::RestartAgent && phase == OpExecPhase::FencingRollback;
            let admitted = other.admitted();
            assert_eq!(admitted.is_ok(), expected, "{operation:?} {phase:?}");
            assert!(expected || conflict(admitted));
        }
    }
    assert!(conflict(fixture.admitted_at("yesterday")));
    let mut other = fixture.clone();
    other.receipt = Receipt::Restart {};
    assert!(conflict(other.admitted()));
}

#[tokio::test]
async fn a_rollback_that_no_longer_answers_is_not_written() {
    let fixture = fixture();
    let with = |change: fn(&mut Fixture)| {
        let mut other = fixture.clone();
        change(&mut other);
        other
    };
    let mut fenced = fixture.lineage();
    let lease = fenced[0].get_document_mut("op_lease").unwrap();
    lease.insert("op_fence", 10_i64);
    let (settled, sent) = settle(&fixture, fenced, None).await;
    assert!(matches!(
        settled,
        Ok(Body::Unchanged(TransitionOutcome::StaleFence))
    ));
    assert!(sent.is_empty());
    let changed = with(|other| other.agent.updated_at = AT.into());
    let (settled, sent) = settle(&fixture, changed.lineage(), None).await;
    assert!(matches!(
        settled,
        Ok(Body::Unchanged(TransitionOutcome::Superseded))
    ));
    assert_eq!(steps(&sent), WRITES[..1]);
    // A longer lease of the same holder is the same authority.
    let renewed = with(|other| {
        other.lease.lease_until_ms += 1;
        other
            .agent
            .hydrate_operation_lease(Some(other.lease.clone()));
    });
    let (settled, _) = settle(&fixture, renewed.lineage(), None).await;
    assert!(matches!(settled, Ok(Body::Write(_))));

    let changes: [(&str, fn(&mut Fixture)); 24] = [
        ("reserved operation", |other| {
            other.reservation.insert("operation_id", "other");
        }),
        ("reserved effect", |other| {
            other.reservation.insert("action_key", "other");
        }),
        ("reserved fence", |other| {
            other.reservation.insert("write_fence", 8_i64);
        }),
        ("reserved authority", |other| {
            other.reservation.insert("authority_fence", 11_i64);
        }),
        ("no reserved operation", |other| {
            other.reservation.remove("operation_id");
        }),
        ("no reserved effect", |other| {
            other.reservation.remove("action_key");
        }),
        ("no reserved fence", |other| {
            other.reservation.remove("write_fence");
        }),
        ("no reserved authority", |other| {
            other.reservation.remove("authority_fence");
        }),
        ("narrow reserved fence", |other| {
            other.reservation.insert("write_fence", 9_i32);
        }),
        ("reply fence", |other| {
            answered(&mut other.receipt).1.authority_fence = 11;
        }),
        ("equal fence", |other| {
            answered(&mut other.receipt).1.authority_fence = 9;
            other.reservation.insert("authority_fence", 9_i64);
        }),
        ("live process", |other| {
            answered(&mut other.receipt).1.receipt.live_processes = 1;
        }),
        ("slot", |other| {
            answered(&mut other.receipt).1.receipt.slot = layer3_adapter::AgentSlot::new("other");
        }),
        ("reply effect", |other| {
            answered(&mut other.receipt).1.receipt.rt_op_id = "other".into();
        }),
        ("original fence", |other| {
            answered(&mut other.receipt).0.originating_fence = 7;
        }),
        ("workspace", |other| {
            answered(&mut other.receipt).0.workspace_id = Some("other".into());
        }),
        ("no workspace", |other| {
            answered(&mut other.receipt).0.workspace_id = None;
        }),
        ("sandbox of the reply", |other| {
            answered(&mut other.receipt).0.runtime.sandbox_id = "other".into();
        }),
        ("generation of the reply", |other| {
            answered(&mut other.receipt).0.runtime.generation += 1;
        }),
        ("boot of the reply", |other| {
            answered(&mut other.receipt).0.runtime.boot_id = "f".repeat(32);
        }),
        ("home of the reply", |other| {
            answered(&mut other.receipt).0.runtime.home_identity = "f".repeat(43);
        }),
        ("worktree", |other| other.source().worktree_revision = 2),
        ("accepted operation", |other| {
            other.accepted.operation_id = "other".into();
        }),
        ("present runtime", |other| {
            let runtime = other.sandbox.runtime.as_mut().unwrap();
            runtime.boot_id = Some("f".repeat(32));
        }),
    ];
    for (name, change) in changes {
        let other = with(change);
        let (settled, sent) = settle(&other, other.lineage(), None).await;
        let refused = matches!(settled, Err(BodyError::Domain(SandboxStoreError::Conflict)));
        assert!(refused, "{name}");
        assert_eq!(steps(&sent), WRITES[..1], "{name}");
    }
    // The stored Restart is changed after its predecessor was recorded.
    let edits: [(&str, fn(&mut Document), bool); 5] = [
        (
            "no reservation",
            |row| drop(row.remove(RESTART_ROLLBACK_RESERVATION)),
            true,
        ),
        (
            "no restart",
            |row| drop(row.remove(ACTIVE_RESTART_FIELD)),
            true,
        ),
        (
            "no source",
            |row| {
                let restart = row.get_document_mut(ACTIVE_RESTART_FIELD).unwrap();
                restart.insert("source", Bson::Null);
            },
            true,
        ),
        (
            "conversation",
            |row| {
                let restart = row.get_document_mut(ACTIVE_RESTART_FIELD).unwrap();
                let source = restart.get_document_mut("source").unwrap();
                source.insert("conversation_id", "other");
            },
            true,
        ),
        (
            "unreadable restart",
            |row| drop(row.insert(ACTIVE_RESTART_FIELD, 7)),
            false,
        ),
    ];
    for (name, edit, refused) in edits {
        let mut lineage = fixture.lineage();
        edit(&mut lineage[0]);
        let (settled, sent) = settle(&fixture, lineage, None).await;
        match settled {
            Err(BodyError::Domain(SandboxStoreError::Conflict)) => assert!(refused, "{name}"),
            Err(BodyError::Domain(SandboxStoreError::Corrupt(_))) => assert!(!refused, "{name}"),
            _ => panic!("{name}: another answer"),
        }
        assert_eq!(steps(&sent), WRITES[..1], "{name}");
    }
}

#[tokio::test]
async fn a_lost_or_failed_write_ends_the_rollback_at_its_place() {
    let fixture = fixture();
    for index in 1..=4 {
        let own = Some((WRITES[index], 0, missed()));
        let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
        match settled {
            Ok(Body::Unchanged(TransitionOutcome::Superseded)) => assert_eq!(index, 4),
            Err(BodyError::Domain(SandboxStoreError::Conflict)) => assert!(index < 4, "{index}"),
            _ => panic!("{index}: another answer"),
        }
        assert_eq!(steps(&sent), WRITES[..=index], "{index}");
    }
    for index in 0..WRITES.len() {
        let own = Some((WRITES[index], 0, refused("no write")));
        let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
        let (error, fence) = match settled {
            Err(BodyError::Driver(error)) => (error, false),
            Err(BodyError::Fence(error)) => (error, true),
            _ => panic!("{index}: the driver error is lost"),
        };
        assert_eq!(fence, index == 0, "{index}");
        assert!(error.to_string().contains("no write"), "{index}: {error}");
        assert_eq!(steps(&sent), WRITES[..=index], "{index}");
    }
}

fn unknown<W>(write: W) -> Completion<TransitionOutcome, W> {
    Completion::Unknown {
        write,
        error: Error::custom("no answer"),
        operation_time: Some(Timestamp {
            time: 9,
            increment: 1,
        }),
    }
}

/// A peer that answers every read of an Agent with this reply.
async fn reading(row: Result<Option<Document>, &'static str>) -> Peer {
    Peer::start(move |command| {
        command.get_str("find").ok()?;
        match &row {
            Ok(row) => found(command, row.clone().into_iter().collect()),
            Err(text) => Some(refused(text)),
        }
    })
    .await
}

/// Require one majority read of the Agent with this filter.
fn read_once(peer: &Peer, filter: &Document) {
    let sent = peer.sent();
    assert_eq!(steps(&sent), ["find agents"]);
    assert_eq!(sent[0].get_document("filter").unwrap(), filter);
    let concern = sent[0].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");
}

fn unavailable<T>(answer: Result<T, SandboxStoreError>, text: &str) {
    match answer {
        Err(SandboxStoreError::Unavailable(detail)) => assert!(detail.contains(text), "{detail}"),
        _ => panic!("another answer than {text}"),
    }
}

#[tokio::test]
async fn an_unknown_rollback_is_applied_only_with_its_proofs() {
    let fixture = fixture();
    let rollback = fixture.admitted().unwrap();
    let [operation, finality] = fixture.proofs();
    let write = || SettledRollback {
        authority: 10,
        operation: operation.clone(),
        finality: finality.clone(),
    };
    let peer = reading(Ok(None)).await;
    let core = peer.store();
    for outcome in [
        TransitionOutcome::Applied,
        TransitionOutcome::StaleFence,
        TransitionOutcome::Superseded,
    ] {
        let answer = rollback.finish(&core, Completion::Unchanged(outcome)).await;
        assert_eq!(answer.unwrap(), outcome);
    }
    let answer = rollback.finish(&core, Completion::Committed(write()));
    assert_eq!(answer.await.unwrap(), TransitionOutcome::Applied);
    assert!(peer.sent().is_empty());

    let filter = doc! {
        "_id": "agt_fixture", "status": "stopped", "op_lease.op_fence": 10_i64,
        "agent_settled_operation": &operation, (ROLLBACK_STOP_FINALITY): &finality,
    };
    let answer = rollback.finish(&core, unknown(write())).await;
    unavailable(answer, "Restart rollback settlement is unconfirmed");
    read_once(&peer, &filter);
    let peer = reading(Ok(Some(fixture.row()))).await;
    let answer = rollback.finish(&peer.store(), unknown(write())).await;
    assert_eq!(answer.unwrap(), TransitionOutcome::Applied);
    read_once(&peer, &filter);
    let peer = reading(Err("no read")).await;
    let answer = rollback.finish(&peer.store(), unknown(write())).await;
    unavailable(answer, "no read");
}

#[test]
fn only_a_running_restart_is_reserved() {
    let live = ReservationGuard::LiveLease;
    let past = ReservationGuard::PastCutoff;
    let causes = [
        None,
        Some(RollbackCause::Deadline),
        Some(RollbackCause::EffectRefused),
        Some(RollbackCause::CreateCredentialExpiry),
    ];
    for operation in OPERATIONS {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            for (index, cause) in causes.into_iter().enumerate() {
                let expected = match (phase, index) {
                    (OpExecPhase::Executing, 1) => Some((past, true)),
                    (OpExecPhase::Executing, 2) => Some((live, true)),
                    (OpExecPhase::FencingRollback, 0) => Some((live, false)),
                    _ => None,
                };
                let expected = expected.filter(|_| operation == MajorOpKind::RestartAgent);
                assert_eq!(
                    reservation_plan(operation, phase, cause),
                    expected.map(|(guard, extends)| ReservationPlan { guard, extends }),
                    "{operation:?} {phase:?} {index}"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_rollback_is_reserved_under_its_own_time_conditions() {
    let live = live_lease_expression();
    let deadline = doc! {"$or": [
        &live, {"$gte": ["$op_lease.lease_until_ms", "$op_lease.deadline_at_ms"]},
    ]};
    let cutoff = doc! {"$lte": [
        {"$subtract": ["$op_lease.deadline_at_ms", RESTART_AGENT_ROLLBACK_HEADROOM_MS]},
        {"$toLong": "$$NOW"},
    ]};
    let always = doc! {"$literal": true};
    let duration = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    let extended = SERVER_TIME_MS + duration;
    let executing = OpExecPhase::Executing;
    for (phase, cause, held, guard, until) in [
        (
            executing,
            Some(RollbackCause::Deadline),
            5_000,
            [&deadline, &cutoff],
            Some(extended),
        ),
        (
            executing,
            Some(RollbackCause::EffectRefused),
            extended + 1,
            [&live, &always],
            Some(extended + 1),
        ),
        (
            OpExecPhase::FencingRollback,
            None,
            5_000,
            [&live, &always],
            None,
        ),
    ] {
        let mut fixture = fixture();
        fixture.lease.phase = phase;
        fixture.lease.lease_until_ms = held;
        let peer = reading(Ok(Some(fixture.row()))).await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let planned = plan(&core, &fixture.agent, &fixture.lease, cause)
            .await
            .unwrap();
        let mut session = peer.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let written = planned.reserve((&log, &core), fence_effect, scope).await;
        assert!(matches!(written, Ok(Body::Write(()))));
        let sent = peer.sent();
        assert_eq!(steps(&sent), ["insert fences", "update agents"]);
        let (filter, change) = update(&sent[1]);
        let mut predicate = doc! {
            "owner": "owner", "sandbox_id": "sbx_lifecycle", "workspace_id": "wks_fixture",
            "worktree_id": "wkt_fixture", "revision": 11_i64,
        };
        let renewed = insert_renewed_lease_filter(&mut predicate, &fixture.lease).unwrap();
        let [first, second] = guard;
        predicate.insert("$expr", doc! {"$and": [first, second, renewed]});
        let named = lifecycle_admission_filter("agt_fixture", Some(9), "restarting", predicate);
        assert_eq!(filter, &named.unwrap());
        let mut expected = doc! {"$set": {
            "op_lease.phase": "fencing_rollback",
            (RESTART_ROLLBACK_RESERVATION): &fixture.reservation,
        }};
        if let Some(until) = until {
            expected.insert("$max", doc! {"op_lease.lease_until_ms": until});
        }
        assert_eq!(change, &expected);
        let answer = planned.finish(&core, Completion::Committed(())).await;
        let mut lease = fixture.lease.clone();
        lease.phase = OpExecPhase::FencingRollback;
        lease.lease_until_ms = until.unwrap_or(held);
        assert_eq!(answer.unwrap(), (TransitionOutcome::Applied, Some(lease)));
    }
}

#[tokio::test]
async fn a_reservation_gives_its_lease_back_only_when_it_is_written() {
    let fixture = fixture();
    let (agent, lease) = (&fixture.agent, &fixture.lease);
    for (fence, outcome) in [
        (10_i64, TransitionOutcome::StaleFence),
        (9, TransitionOutcome::Superseded),
    ] {
        let mut row = fixture.row();
        row.get_document_mut("op_lease")
            .unwrap()
            .insert("op_fence", fence);
        let lineage = [row, doc! {}, doc! {}, doc! {}];
        let own = Some(("update agents", 0, missed()));
        let peer = lineage_peer(lineage, doc! {}, own).await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let planned = plan(&core, agent, lease, None).await.unwrap();
        let mut session = peer.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let written = planned.reserve((&log, &core), fence_effect, scope).await;
        let Ok(Body::Unchanged(answer)) = written else {
            panic!("the reservation is written");
        };
        assert_eq!(answer, outcome);
        peer.sent();
        let answer = planned.finish(&core, Completion::Unchanged(answer)).await;
        assert_eq!(answer.unwrap(), (outcome, None));
        assert!(peer.sent().is_empty());
    }
    // Neither the ownership nor the write may fail unnoticed.
    for (index, name) in ["insert fences", "update agents"].into_iter().enumerate() {
        let own = Some((name, 0, refused("no write")));
        let peer = lineage_peer(fixture.lineage(), doc! {}, own).await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let planned = plan(&core, agent, lease, None).await.unwrap();
        let mut session = peer.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        match planned.reserve((&log, &core), fence_effect, scope).await {
            Err(BodyError::Fence(_)) => assert_eq!(index, 0),
            Err(BodyError::Driver(_)) => assert_eq!(index, 1),
            _ => panic!("{name}: the driver error is lost"),
        }
        assert_eq!(peer.sent().len(), index + 1);
    }

    let filter = doc! {
        "_id": "agt_fixture", "op_lease.op_fence": 9_i64, "op_lease.op_id": "running-restart",
        "op_lease.phase": "fencing_rollback", (RESTART_ROLLBACK_RESERVATION): &fixture.reservation,
    };
    // The stored lease is given back, not the planned one.
    let mut renewed = fixture.clone();
    renewed.lease.lease_until_ms += 7;
    let peer = reading(Ok(Some(renewed.row()))).await;
    let core = peer.store();
    let planned = plan(&core, agent, lease, None).await.unwrap();
    let answer = planned.finish(&core, unknown(())).await.unwrap();
    assert_eq!(
        answer,
        (TransitionOutcome::Applied, Some(renewed.lease.clone()))
    );
    read_once(&peer, &filter);
    let mut row = fixture.row();
    row.remove("op_lease");
    let peer = reading(Ok(Some(row))).await;
    let core = peer.store();
    let planned = plan(&core, agent, lease, None).await.unwrap();
    assert!(conflict(planned.finish(&core, unknown(())).await));
    for (row, text) in [
        (Ok(None), "Restart rollback reservation is unconfirmed"),
        (Err("no read"), "no read"),
    ] {
        let peer = reading(row).await;
        let core = peer.store();
        let planned = plan(&core, agent, lease, None).await.unwrap();
        unavailable(planned.finish(&core, unknown(())).await, text);
    }
}

#[tokio::test]
async fn a_number_beyond_the_signed_range_is_named() {
    let fixture = fixture();
    let peer = reading(Ok(None)).await;
    let core = peer.store();
    let limit = i64::MAX as u64;
    let corrupt = |answer: SandboxStoreError, field: &str| match answer {
        SandboxStoreError::Corrupt(detail) => assert!(detail.contains(field), "{detail}"),
        _ => panic!("another answer than {field}"),
    };
    for (fence, revision, field) in [
        (limit, 11, Some("Restart rollback authority")),
        (limit + 1, 11, Some("Restart fence")),
        (u64::MAX, 11, None),
        (9, limit + 1, Some("Agent revision")),
    ] {
        let mut other = fixture.clone();
        other.lease.op_fence = fence;
        other.agent.revision = revision;
        let planned = plan(&core, &other.agent, &other.lease, None).await;
        match (planned, field) {
            (Err(SandboxStoreError::Conflict), None) => {}
            (Err(answer), Some(field)) => corrupt(answer, field),
            _ => panic!("{fence}: the reservation is planned"),
        }
    }
    assert!(peer.sent().is_empty());
    let mut other = fixture.clone();
    answered(&mut other.receipt).1.authority_fence = limit + 1;
    let (settled, sent) = settle(&other, other.lineage(), None).await;
    let Err(BodyError::Domain(answer)) = settled else {
        panic!("the reply is settled");
    };
    corrupt(answer, "Restart receiver authority");
    assert_eq!(steps(&sent), WRITES[..1]);
}

#[test]
fn each_step_of_a_rollback_has_its_own_answer() {
    assert_eq!(stop_authority(0), Some(1));
    assert_eq!(stop_authority(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(stop_authority(u64::MAX), None);
    assert_eq!(reserved_until(100, 30, 129), 130);
    assert_eq!(reserved_until(100, 30, 130), 130);
    assert_eq!(reserved_until(100, 30, 131), 131);
    assert_eq!(reserved_until(i64::MAX, 30, 0), i64::MAX);
    assert_eq!(reserved_lease(TransitionOutcome::Applied, 7), Some(7));
    assert_eq!(reserved_lease(TransitionOutcome::StaleFence, 7), None);
    assert_eq!(reserved_lease(TransitionOutcome::Superseded, 7), None);
    assert_eq!(closed_stop_time("one", "one"), Some("one"));
    assert_eq!(closed_stop_time("one", "two"), None);
}

/// Read this row as a control does before it changes the Agent.
async fn snapshot(fixture: &Fixture, row: Document) -> ControlSnapshot {
    let mut lineage = fixture.lineage();
    lineage[0] = row;
    let peer = lineage_peer(lineage, doc! {}, None).await;
    let core = peer.store();
    let mut session = peer.client.start_session().await.unwrap();
    let target = AgentControlTarget::from(&fixture.agent);
    load_control_snapshot(&core, LINEAGE, &target, &mut session, false)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_delete_keeps_the_stop_before_its_restart() {
    let fixture = fixture();
    let mut current = snapshot(&fixture, fixture.row()).await;
    let previous = Some(&fixture.lease);
    for from in STATUSES {
        for to in STATUSES {
            let keeps = from == AgentStatus::Restarting && to == AgentStatus::Deleting;
            assert_eq!(keeps_closed_stop(from, to), keeps, "{from:?} {to:?}");
            current.agent.status = from;
            let mut next = fixture.agent.clone();
            next.status = to;
            let mut expected = next.clone();
            if keeps {
                expected.stopped_at = Some(STOPPED.into());
                expected.stop_reason = Some(AgentStopReason::Owner);
            }
            assert!(preserve_closed_stop(&current, previous, &mut next).is_ok());
            assert!(next == expected, "{from:?} {to:?}");
        }
    }

    let refused = |current: &ControlSnapshot, previous: Option<&ActiveOpLease>| {
        let mut next = fixture.agent.clone();
        next.status = AgentStatus::Deleting;
        let before = next.clone();
        let answer = preserve_closed_stop(current, previous, &mut next);
        assert!(next == before);
        matches!(
            answer,
            Err(ApplyError::Domain(AgentControlStoreError::Conflict))
        )
    };
    current.agent.status = AgentStatus::Restarting;
    assert!(refused(&current, None));
    let mut other = fixture.lease.clone();
    other.op_id = "other".into();
    assert!(refused(&current, Some(&other)));
    let edits: [fn(&mut Document); 6] = [
        |row| drop(row.remove(ACTIVE_RESTART_FIELD)),
        |row| drop(row.insert(ACTIVE_RESTART_FIELD, doc! {"operation_id": "other"})),
        |row| drop(row.remove(PREDECESSOR_FIELD)),
        |row| {
            let stored = row.get_document_mut(PREDECESSOR_FIELD).unwrap();
            stored.remove("stopped_at");
        },
        |row| {
            let stored = row.get_document_mut(PREDECESSOR_FIELD).unwrap();
            stored.insert("stopped_at", Bson::Null);
        },
        |row| {
            let stored = row.get_document_mut(PREDECESSOR_FIELD).unwrap();
            stored.insert("stopped_at", "2026-01-01T00:00:59Z");
        },
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let mut other = snapshot(&fixture, fixture.row()).await;
        other.agent.status = AgentStatus::Restarting;
        edit(&mut other.row);
        assert!(refused(&other, previous), "{index}");
    }
}

#[test]
fn the_source_of_a_restart_keeps_every_value() {
    let mut fixture = fixture();
    let source = fixture.source();
    source.worktree_revision = 6;
    source.conversation_id = "conversation".into();
    source.stop.runtime = AgentRuntimeLineage {
        sandbox_id: SandboxId("sandbox".into()),
        generation: 7,
        home_identity: "home".into(),
        boot_id: "boot".into(),
    };
    let from = restarted_from("operation", source);
    assert_eq!(from.operation, "operation");
    assert_eq!(from.sandbox, "sandbox");
    assert_eq!((from.generation, from.worktree_revision), (7, 6));
    assert_eq!((from.boot, from.home), ("boot", "home"));
    assert_eq!(from.conversation, "conversation");
}
