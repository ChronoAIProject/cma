//! The end of a Restart whose Agent is ready again, with real rows, leases, replies and log entries.
use super::{
    checkpoint_receipt::capturing,
    control_parents::every_control_error,
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    owner_stop::{
        conflict, inserted, lineage_peer, missed, refused, steps, update, Own, LINEAGE, STEPS,
    },
    publication_history::{stopping, stored, OPERATIONS, STATUSES},
    restart_work::{next_open, restart_row, restarting},
    startup_open_codec,
};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_control_attempt::{Body, BodyError, Completion},
    agent_control_lineage::snapshot::{LineageError, LineageReaders},
    agent_control_transaction::insert_renewed_lease_filter,
    agent_log_codec::log_document,
    agent_log_segments::transaction_scope::TransactionScope,
    agent_log_storage::INTEGRITY_FIELD,
    agent_restart_dispatch::{
        live_restart_expression, rules::EffectOrigin, PinnedRestartDispatch,
        PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
    },
    agent_restart_predecessor::ACTIVE_RESTART_FIELD,
    agent_restart_receipt::{RecordedRestart, CONNECTION_FIELD},
    agent_restart_work::DISPATCH_FIELD,
    agent_worker_transaction::{
        publication_parents::rules::JudgedLineage,
        restart_ready::{finish, lineage_refusal, publication::*, rules::*},
    },
    guarded::{lifecycle_admission_filter, TransitionOutcome},
    restart_ready_custody::RestartReadyGuards,
    sandbox_storage::agent_records::{agent_document, agent_replacement_fields},
    work_publication::for_collection,
    workspaces::workspace_document,
    worktrees::worktree_document,
    DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::record_bson;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{
        AgentRestartAcceptance, AgentRestartSource, AgentWorkPublicationLineage,
        AgentWorkPublicationParents, SandboxStoreError,
    },
    Agent, AgentCleanupDebt, AgentLogEntry, AgentLogKind, AgentStatus, AgentStopReason, Sandbox,
    SandboxEvent, SandboxEventKind, SandboxStatus, Workspace, WorkspaceStatus, Worktree,
    WorktreeStatus,
};
use layer3_adapter::{
    wire::v4::{
        AgentProcessPlan, MutationProvenance, ReopenAgent, Reopened, RestartAgentPayload,
        RestartAgentReceipt, RestartAgentResponse, RuntimeIdentity,
    },
    AgentOpenRequest, AgentSlot, ConversationId, RuntimeOptions,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document, Timestamp};
use serde::Serialize;

const AT: &str = "2026-12-31T00:01:00Z";
const CONVERSATION: &str = "kept-conversation";
/// Every write of a published Restart.
const WRITES: [&str; 9] = [
    "update agents",
    "insert agent_log",
    "insert agent_log",
    "insert fences",
    "update worktrees",
    "update workspaces",
    "update sandboxes",
    "update agents",
    "insert sandbox_events",
];

/// The receipt as the runtime owner keeps it: a Restart with its reply, or another control.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum Answered {
    Restart {
        provenance: MutationProvenance,
        response: RestartAgentResponse,
    },
    Stop {},
}

fn parts(receipt: &Answered) -> Option<(&MutationProvenance, &RestartAgentResponse)> {
    match receipt {
        Answered::Restart {
            provenance,
            response,
        } => Some((provenance, response)),
        Answered::Stop {} => None,
    }
}

/// A restarting Agent, its pinned dispatch, and the reply of the runtime that opened it again.
#[derive(Clone)]
pub(super) struct Fixture {
    pub(super) agent: Agent,
    pub(super) lease: ActiveOpLease,
    pub(super) accepted: AgentRestartAcceptance,
    pub(super) dispatch: PinnedRestartDispatch,
    receipt: Answered,
    pub(super) sandbox: Sandbox,
    pub(super) workspace: Workspace,
    pub(super) worktree: Worktree,
}

fn attachment(effect: &str, resume: &str) -> AgentOpenRequest {
    let options = RuntimeOptions {
        slot: AgentSlot::new("agt_fixture"),
        ..RuntimeOptions::default()
    };
    AgentOpenRequest::new(effect, options, Some(resume.into()))
}

pub(super) fn fixture() -> Fixture {
    let claim = startup_open_codec::claim();
    let (mut sandbox, workspace, mut worktree) = (claim.sandbox, claim.workspace, claim.worktree);
    sandbox.status = SandboxStatus::Active;
    sandbox.credential.delivered = true;
    worktree.status = WorktreeStatus::Ready;
    let binding = sandbox.runtime.as_ref().unwrap();
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let runtime = RuntimeIdentity {
        sandbox_id: sandbox.id.to_string(),
        generation: binding.provision_generation.unwrap(),
        home_identity: home.attachment().unwrap().identity().unwrap(),
        boot_id: binding.boot_id.clone().unwrap(),
    };
    let (mut agent, lease, mut accepted) = restarting();
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let stop = &mut accepted.source.as_mut().unwrap().stop;
    stop.runtime.generation = runtime.generation;
    stop.runtime.boot_id = runtime.boot_id.clone();
    stop.runtime.home_identity = runtime.home_identity.clone();
    agent.revision = 11;
    agent.conversation.last_seq = 2;
    let debt = AgentCleanupDebt::open("open-agent".into(), "0".repeat(64));
    agent.work.cleanup_debt.push(debt);
    agent.hydrate_operation_lease(Some(lease.clone()));

    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent")
        .to_string();
    let slot = AgentSlot::new(agent.id.as_str());
    let payload = RestartAgentPayload {
        rt_op_id: effect.clone(),
        agent: ReopenAgent {
            agent_id: slot.clone(),
            conversation_id: ConversationId::new(CONVERSATION),
            cwd: "/home/cma/workspace-test/.worktrees/wt-1".into(),
            home: "/home/cma/.cma/agents/fixture/home".into(),
            launch: AgentProcessPlan {
                program: "fixture".into(),
                args: Vec::new(),
                env: Default::default(),
            },
        },
    };
    let provenance = MutationProvenance {
        originating_fence: 8,
        runtime,
        workspace_id: Some(agent.workspace_id.to_string()),
    };
    let dispatch = PinnedRestartDispatch {
        operation_id: lease.op_id.clone(),
        write_fence: 9,
        payload_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
        payload,
        provenance: provenance.clone(),
        attachment: attachment(&effect, CONVERSATION),
        stream_id: None,
    };
    let response = RestartAgentResponse {
        authority_fence: 9,
        receipt: RestartAgentReceipt {
            rt_op_id: effect,
            reopened: Reopened {
                agent_id: slot,
                conversation_id: ConversationId::new(CONVERSATION),
            },
        },
        runtime_status: None,
    };
    Fixture {
        agent,
        lease,
        accepted,
        dispatch,
        receipt: Answered::Restart {
            provenance,
            response,
        },
        sandbox,
        workspace,
        worktree,
    }
}

impl Fixture {
    fn with(&self, change: fn(&mut Self)) -> Self {
        let mut other = self.clone();
        change(&mut other);
        other
    }

    fn source(&mut self) -> &mut AgentRestartSource {
        self.accepted.source.as_mut().unwrap()
    }

    fn answered(&mut self) -> (&mut MutationProvenance, &mut RestartAgentResponse) {
        match &mut self.receipt {
            Answered::Restart {
                provenance,
                response,
            } => (provenance, response),
            Answered::Stop {} => panic!("the fixture is a Restart"),
        }
    }

    /// Change the authority of the reply and of the pinned effect together.
    fn authority(&mut self, change: fn(&mut MutationProvenance)) {
        change(self.answered().0);
        change(&mut self.dispatch.provenance);
    }

    /// Change the effect that the reply and the pinned dispatch name.
    fn renamed(&mut self) {
        self.answered().1.receipt.rt_op_id = "other".into();
        self.dispatch.payload.rt_op_id = "other".into();
        self.dispatch.attachment = attachment("other", CONVERSATION);
    }

    fn admitted(&self) -> Result<AdmittedReopen<'_, Answered>, SandboxStoreError> {
        self.admitted_at(AT)
    }

    fn admitted_at<'a>(
        &'a self,
        at: &'a str,
    ) -> Result<AdmittedReopen<'a, Answered>, SandboxStoreError> {
        ReopenedRestart {
            agent: &self.agent,
            lease: &self.lease,
            dispatch: &self.dispatch,
            receipt: &self.receipt,
            parts,
            published_at: at,
        }
        .admitted()
    }

    /// The log of the Agent: its creation and its first conversation.
    pub(super) fn history(&self) -> [AgentLogEntry; 2] {
        let (_, log) = stopping();
        let opened = AgentLogEntry {
            kind: AgentLogKind::ConversationOpened {
                conversation_id: CONVERSATION.into(),
                runtime_generation: 3,
            },
            ..log[1].clone()
        };
        [log[0].clone(), opened]
    }

    /// The row of the Agent with its Restart, its pinned dispatch and the proof of its log.
    pub(super) fn row(&self) -> Document {
        let mut row = agent_document(&self.agent).unwrap();
        row.extend(stored(&self.agent, &self.history()));
        row.extend(restart_row(&self.lease, &self.accepted));
        row.insert(
            PINNED_RESTART_DISPATCH,
            record_bson(&self.dispatch).unwrap(),
        );
        row
    }

    /// The rows of this Agent and of its parents in the order of their reads.
    pub(super) fn lineage_of(&self, row: Document) -> [Document; 4] {
        let mut sandbox =
            doc! {"_id": self.sandbox.id.as_str(), "record": record_bson(&self.sandbox).unwrap()};
        // The store keeps the operation of a Sandbox in its own column.
        if let Some(lease) = self.sandbox.operation_lease() {
            sandbox.insert("op_lease", record_bson(lease).unwrap());
        }
        [
            row,
            worktree_document(&self.worktree).unwrap(),
            workspace_document(&self.workspace).unwrap(),
            sandbox,
        ]
    }

    fn lineage(&self) -> [Document; 4] {
        self.lineage_of(self.row())
    }

    /// The ready Agent as its publication writes it.
    fn ready(&self) -> Agent {
        let mut agent = self.agent.clone();
        agent.status = AgentStatus::Ready;
        agent.updated_at = AT.into();
        agent.ready_at = Some(AT.into());
        agent.hydrate_operation_fence(9);
        agent.work.cleanup_debt.clear();
        agent.work.settle(AT.into());
        agent.conversation.runtime_generation = Some(4);
        agent.conversation.last_seq = 4;
        agent.revision = 12;
        agent
    }

    /// The two entries that end the Restart.
    fn entries(&self) -> [AgentLogEntry; 2] {
        let entry = |seq, kind| AgentLogEntry {
            agent_id: self.agent.id.clone(),
            seq,
            appended_at: AT.into(),
            kind,
        };
        [
            entry(
                3,
                AgentLogKind::ConversationOpened {
                    conversation_id: CONVERSATION.into(),
                    runtime_generation: 4,
                },
            ),
            entry(
                4,
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Restarting,
                    to: AgentStatus::Ready,
                },
            ),
        ]
    }

    /// The four fields that only this publication writes.
    fn proof(&self) -> ReopenProof {
        let binding = self.sandbox.runtime.as_ref().unwrap();
        let stream = self.dispatch.stream_id.map(|id| id.to_string());
        ReopenProof {
            operation: doc! {
                "operation_id": "running-restart", "op_fence": 9_i64,
                "observation_generation": 12_i64,
            },
            finality: record_bson(&self.receipt).unwrap(),
            attachment: doc! {
                "version": 1_i64,
                "runtime_id": "runtime-abc",
                "provision_generation": 12_i64,
                "boot_id": binding.boot_id.as_deref(),
                "rt_op_id": &self.dispatch.payload.rt_op_id,
                "authority_fence": 9_i64,
                "conversation_id": CONVERSATION,
                "conversation_generation": 4_i64,
                "stream_id": stream,
            },
            dispatch: record_bson(&self.dispatch).unwrap(),
        }
    }
}

fn writes(peer: &Peer) -> Vec<Document> {
    let mut sent = peer.sent();
    sent.retain(|command| {
        let name = command.keys().next().unwrap();
        matches!(name.as_str(), "insert" | "update")
    });
    sent
}

type Settled = Result<Body<TransitionOutcome, PublishedRestart>, BodyError>;

/// Publish this Restart at this time on these rows, and name every write in its order.
async fn settle_at(
    fixture: &Fixture,
    at: &str,
    lineage: [Document; 4],
    own: Own,
) -> (Settled, Vec<Document>) {
    let tail = log_document(&fixture.history()[1]).unwrap();
    let peer = lineage_peer(lineage, tail, own).await;
    let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let mut session = peer.client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let restart = fixture.admitted_at(at).unwrap();
    let settled = restart.settle((log.logs(), &core), &STEPS, scope).await;
    assert!(log.scans().is_empty(), "the proved log is not scanned");
    (settled, writes(&peer))
}

async fn settle(fixture: &Fixture, lineage: [Document; 4], own: Own) -> (Settled, Vec<Document>) {
    settle_at(fixture, AT, lineage, own).await
}

#[tokio::test]
async fn a_reopened_agent_is_published_with_its_log_its_connection_and_its_event() {
    for stream in [None, Some(uuid::Uuid::from_u128(7))] {
        let mut fixture = fixture();
        fixture.dispatch.stream_id = stream;
        let (settled, sent) = settle(&fixture, fixture.lineage(), None).await;
        let Ok(Body::Write(PublishedRestart { proof, history })) = settled else {
            panic!("the Restart is not published");
        };
        assert_eq!(steps(&sent), WRITES);
        assert_eq!(proof, fixture.proof());
        let entries = fixture.entries();
        match history {
            RecordedRestart::Legacy(written) => assert_eq!(written, entries),
            RecordedRestart::Segmented(_) => panic!("the log is not segmented"),
        }

        let (filter, change) = update(&sent[0]);
        let mut predicate = doc! {
            "revision": 11_i64, "last_seq": 2_i64, "record.conversation.last_seq": 2_i64,
            (ACTIVE_RESTART_FIELD): record_bson(&fixture.accepted).unwrap(),
            (PINNED_RESTART_DISPATCH): &proof.dispatch,
        };
        let renewed = insert_renewed_lease_filter(&mut predicate, &fixture.lease).unwrap();
        predicate.insert("$expr", doc! {"$and": [live_restart_expression(), renewed]});
        let named = lifecycle_admission_filter("agt_fixture", Some(9), "restarting", predicate);
        let mut named = named.unwrap();
        named.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        let peer = Peer::start(|_| None).await;
        let log = HistoryLog::new(&peer, Ok(vec![]));
        assert_eq!(filter, &for_collection(&log.base.agents, named).unwrap());

        let agent = fixture.ready();
        assert_eq!(change.len(), 1);
        let mut fields = change.get_document("$set").unwrap().clone();
        let integrity = fields.remove(INTEGRITY_FIELD).unwrap();
        let integrity = integrity.as_document().unwrap();
        assert_eq!(integrity.get_i64("head_seq").unwrap(), 4);
        assert_eq!(integrity.get_i64("bound_agent_revision").unwrap(), 12);
        let connection = record_bson(&fixture.dispatch.attachment).unwrap();
        let mut own = agent_replacement_fields(&agent).unwrap();
        own.insert("last_seq", 4_i64);
        own.insert(CONNECTION_FIELD, connection);
        own.insert("runtime_attachment", &proof.attachment);
        own.insert("agent_restart_finality", &proof.finality);
        own.insert(SETTLED_RESTART_DISPATCH, &proof.dispatch);
        own.insert("agent_settled_operation", &proof.operation);
        for (field, value) in &own {
            assert_eq!(fields.get(field), Some(value), "{field}");
        }
        assert_eq!(fields.len(), own.len());

        for (entry, command) in entries.iter().zip(&sent[1..3]) {
            assert_eq!(inserted(command), &log_document(entry).unwrap());
        }
        assert_eq!(inserted(&sent[3]).get_str("_id").unwrap(), "agt_fixture");
        for command in &sent[4..7] {
            let marker = update(command).1.get_document("$set").unwrap();
            let marker: Vec<_> = marker.values().collect();
            assert_eq!(marker, [&Bson::from("running-restart")]);
        }
        let (filter, change) = update(&sent[7]);
        let written = doc! {
            "revision": 12_i64, "agent_settled_operation": &proof.operation,
            (PINNED_RESTART_DISPATCH): &proof.dispatch,
        };
        let conditions = filter.get_array("$and").unwrap();
        assert!(conditions.contains(&Bson::Document(written)), "{filter}");
        let ended = doc! {"$unset": {
            "control_restart_active_v1": "", "control_restart_dispatch_v1": "",
            "agent_restart_dispatch": "", "control_restart_stream_v1": "",
            "control_restart_relay_predecessor": "",
        }};
        assert_eq!(change, &ended);
        let event = SandboxEvent {
            sandbox_id: agent.sandbox_id.clone(),
            seq: 7,
            appended_at: AT.into(),
            kind: SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from: AgentStatus::Restarting,
                to: AgentStatus::Ready,
            },
        };
        let written = inserted(&sent[8]).get("event");
        assert_eq!(written, Some(&serialize_to_bson(&event).unwrap()));
    }
}

#[test]
fn only_the_reply_to_the_pinned_restart_is_admitted() {
    let fixture = fixture();
    assert!(fixture.admitted().is_ok());
    for operation in OPERATIONS {
        for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
            let mut other = fixture.clone();
            other.lease.op_kind = operation;
            other.lease.phase = phase;
            let expected =
                operation == MajorOpKind::RestartAgent && phase == OpExecPhase::Executing;
            let admitted = other.admitted();
            assert_eq!(admitted.is_ok(), expected, "{operation:?} {phase:?}");
            assert!(expected || conflict(admitted));
        }
    }
    let changes: [(&str, fn(&mut Fixture)); 23] = [
        ("another control", |other| other.receipt = Answered::Stop {}),
        ("no fence", |other| {
            other.lease.op_fence = 0;
            other.answered().1.authority_fence = 0;
            other.dispatch.write_fence = 0;
        }),
        ("reply fence", |other| {
            other.answered().1.authority_fence = 8;
        }),
        ("slot", |other| {
            other.answered().1.receipt.reopened.agent_id = AgentSlot::new("other");
        }),
        ("effect", Fixture::renamed),
        ("reply effect", |other| {
            other.answered().1.receipt.rt_op_id = "other".into();
        }),
        ("pinned effect", |other| {
            other.dispatch.payload.rt_op_id = "other".into();
        }),
        ("attached effect", |other| {
            other.dispatch.attachment = attachment("other", CONVERSATION);
        }),
        ("seal", |other| {
            other.dispatch.attachment.request_sha256 = "0".repeat(64);
        }),
        ("original fence", |other| {
            other.authority(|authority| authority.originating_fence = 7);
        }),
        ("workspace", |other| {
            other.authority(|authority| authority.workspace_id = Some("other".into()));
        }),
        ("no workspace", |other| {
            other.authority(|authority| authority.workspace_id = None);
        }),
        ("operation", |other| {
            other.dispatch.operation_id = "other".into();
        }),
        ("pinned fence", |other| other.dispatch.write_fence = 8),
        ("sandbox of the reply", |other| {
            other.answered().0.runtime.sandbox_id = "other".into();
        }),
        ("generation of the reply", |other| {
            other.answered().0.runtime.generation += 1;
        }),
        ("home of the reply", |other| {
            other.answered().0.runtime.home_identity = "f".repeat(43);
        }),
        ("boot of the reply", |other| {
            other.answered().0.runtime.boot_id = "f".repeat(32);
        }),
        ("fence of the reply", |other| {
            other.answered().0.originating_fence = 7;
        }),
        ("workspace of the reply", |other| {
            other.answered().0.workspace_id = Some("other".into());
        }),
        ("no workspace of the reply", |other| {
            other.answered().0.workspace_id = None;
        }),
        ("fence of the pinned effect", |other| {
            other.dispatch.provenance.originating_fence = 7;
        }),
        ("no workspace of the pinned effect", |other| {
            other.dispatch.provenance.workspace_id = None;
        }),
    ];
    for (name, change) in changes {
        assert!(conflict(fixture.with(change).admitted()), "{name}");
    }
}

#[tokio::test]
async fn a_restart_is_published_only_for_the_agent_that_it_left() {
    let fixture = fixture();
    let mut fenced = fixture.lineage();
    let lease = fenced[0].get_document_mut("op_lease").unwrap();
    lease.insert("op_fence", 10_i64);
    let (settled, sent) = settle(&fixture, fenced, None).await;
    assert!(matches!(
        settled,
        Ok(Body::Unchanged(TransitionOutcome::StaleFence))
    ));
    assert!(sent.is_empty());
    // A longer lease of the same holder is the same authority.
    let renewed = fixture.with(|other| {
        other.lease.lease_until_ms += 1;
        let lease = other.lease.clone();
        other.agent.hydrate_operation_lease(Some(lease));
    });
    let (settled, _) = settle(&fixture, renewed.lineage(), None).await;
    assert!(matches!(settled, Ok(Body::Write(_))));

    let superseded = |name: &str, settled: Settled, sent: Vec<Document>| {
        let refused = matches!(settled, Ok(Body::Unchanged(TransitionOutcome::Superseded)));
        assert!(refused, "{name}");
        assert!(sent.is_empty(), "{name}");
    };
    let changed = fixture.with(|other| other.agent.updated_at = AT.into());
    let (settled, sent) = settle(&fixture, changed.lineage(), None).await;
    superseded("changed agent", settled, sent);
    let changes: [(&str, fn(&mut Fixture)); 14] = [
        ("requested stop", |other| {
            other.agent.requested_stop_reason = Some(AgentStopReason::Owner);
        }),
        ("active turn", |other| {
            other.agent.conversation.active_turn = Some(1);
        }),
        ("worktree revision", |other| {
            other.source().worktree_revision = 2;
        }),
        ("sandbox", |other| {
            other.sandbox.status = SandboxStatus::Reviving;
        }),
        ("workspace", |other| {
            other.workspace.status = WorkspaceStatus::Removing;
        }),
        ("worktree", |other| {
            other.worktree.status = WorktreeStatus::Creating;
        }),
        ("present boot", |other| {
            let runtime = other.sandbox.runtime.as_mut().unwrap();
            runtime.boot_id = Some("f".repeat(32));
        }),
        ("sandbox of the runtime", |other| {
            other.authority(|authority| authority.runtime.sandbox_id = "other".into());
        }),
        ("generation of the runtime", |other| {
            other.authority(|authority| authority.runtime.generation += 1);
        }),
        ("boot of the runtime", |other| {
            other.authority(|authority| authority.runtime.boot_id = "f".repeat(32));
        }),
        ("home of the runtime", |other| {
            other.authority(|authority| authority.runtime.home_identity = "f".repeat(43));
        }),
        ("opened conversation", |other| {
            let reopened = &mut other.answered().1.receipt.reopened;
            reopened.conversation_id = ConversationId::new("other");
        }),
        ("resumed conversation", |other| {
            let effect = other.dispatch.attachment.operation_id.clone();
            other.dispatch.attachment = attachment(&effect, "other");
        }),
        ("accepted operation", |other| {
            other.accepted.operation_id = "other".into();
        }),
    ];
    for (name, change) in changes {
        let other = fixture.with(change);
        let (settled, sent) = settle(&other, other.lineage(), None).await;
        superseded(name, settled, sent);
    }
    let mut pinned = fixture.lineage();
    let stored = pinned[0].get_document_mut(PINNED_RESTART_DISPATCH).unwrap();
    stored.insert("write_fence", 8_i64);
    let (settled, sent) = settle(&fixture, pinned, None).await;
    superseded("another pinned dispatch", settled, sent);
    let mut unpinned = fixture.lineage();
    unpinned[0].remove(PINNED_RESTART_DISPATCH);
    let (settled, sent) = settle(&fixture, unpinned, None).await;
    superseded("no pinned dispatch", settled, sent);
    // The row that the write would select has gone.
    let none = doc! {"ok": 1, "cursor": {
        "id": 0_i64, "ns": "peer_fixture.agents", "firstBatch": [],
    }};
    let own = Some(("find agents", 2, none));
    let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
    superseded("no selected row", settled, sent);
}

#[tokio::test]
async fn a_missing_record_and_an_early_time_are_refused() {
    let fixture = fixture();
    let refused = |settled: Settled| match settled {
        Err(BodyError::Domain(error)) => error,
        _ => panic!("another answer"),
    };
    for at in ["1999-01-01T00:00:00Z", "yesterday"] {
        let (settled, sent) = settle_at(&fixture, at, fixture.lineage(), None).await;
        assert_eq!(refused(settled), SandboxStoreError::Conflict, "{at}");
        assert!(sent.is_empty(), "{at}");
    }
    let mut absent = fixture.lineage();
    absent[0].remove(ACTIVE_RESTART_FIELD);
    let (settled, sent) = settle(&fixture, absent, None).await;
    assert_eq!(refused(settled), SandboxStoreError::Conflict);
    assert!(sent.is_empty());
    let mut unreadable = fixture.lineage();
    unreadable[0].insert(ACTIVE_RESTART_FIELD, 7);
    let (settled, sent) = settle(&fixture, unreadable, None).await;
    assert!(matches!(refused(settled), SandboxStoreError::Corrupt(_)));
    assert!(sent.is_empty());
}

#[tokio::test]
async fn a_number_beyond_the_signed_range_is_named() {
    let mut fixture = fixture();
    fixture.agent.revision = i64::MAX as u64;
    let (settled, sent) = settle(&fixture, fixture.lineage(), None).await;
    let Err(BodyError::Domain(SandboxStoreError::Corrupt(detail))) = settled else {
        panic!("the revision is stored");
    };
    assert!(detail.contains("published revision"), "{detail}");
    assert!(sent.is_empty());
}

/// How often the write at this place was sent before it.
fn before(writes: &[&str], index: usize) -> usize {
    let earlier = writes[..index].iter();
    earlier.filter(|name| **name == writes[index]).count()
}

#[tokio::test]
async fn a_lost_or_failed_write_ends_the_publication_at_its_place() {
    let fixture = fixture();
    for index in [0, 4, 5, 6, 7] {
        let own = Some((WRITES[index], before(&WRITES, index), missed()));
        let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
        match settled {
            Ok(Body::Unchanged(TransitionOutcome::Superseded)) => assert_eq!(index, 7),
            Err(BodyError::Domain(SandboxStoreError::Conflict)) => assert!(index < 7, "{index}"),
            _ => panic!("{index}: another answer"),
        }
        assert_eq!(steps(&sent), WRITES[..=index], "{index}");
    }
    for index in 0..WRITES.len() {
        let own = Some((WRITES[index], before(&WRITES, index), refused("no write")));
        let (settled, sent) = settle(&fixture, fixture.lineage(), own).await;
        let (error, fence) = match settled {
            Err(BodyError::Driver(error)) => (error, false),
            Err(BodyError::Fence(error)) => (error, true),
            _ => panic!("{index}: the driver error is lost"),
        };
        assert_eq!(fence, index == 3, "{index}");
        assert!(error.to_string().contains("no write"), "{index}: {error}");
        assert_eq!(steps(&sent), WRITES[..=index], "{index}");
    }
}

#[tokio::test]
async fn an_unknown_publication_is_applied_only_with_its_agent_and_its_log() {
    let fixture = fixture();
    let restart = fixture.admitted().unwrap();
    let (proof, entries) = (fixture.proof(), fixture.entries());
    let write = || PublishedRestart {
        proof: proof.clone(),
        history: RecordedRestart::Legacy(entries.to_vec()),
    };
    let at = Timestamp {
        time: 9,
        increment: 1,
    };
    let unknown = |operation_time| Completion::Unknown {
        write: write(),
        error: super::store_errors::driver_error("no answer"),
        operation_time,
    };
    let mut moved = entries.clone();
    moved[1].appended_at = "2026-12-31T00:02:00Z".into();
    let row = || Some(doc! {"_id": "agt_fixture"});
    type Expected = Result<TransitionOutcome, &'static str>;
    let applied = Ok(TransitionOutcome::Applied);
    let unanswered = |outcome| Completion::Unchanged(outcome);
    let absent = Err("restart publication is absent");
    let unconfirmed = Err("Restart Ready publication is unconfirmed");
    let cases: Vec<(Completion<_, _>, _, &[AgentLogEntry], Expected, usize)> = vec![
        (
            unanswered(TransitionOutcome::StaleFence),
            None,
            &[],
            Ok(TransitionOutcome::StaleFence),
            0,
        ),
        (
            unanswered(TransitionOutcome::Superseded),
            None,
            &[],
            Ok(TransitionOutcome::Superseded),
            0,
        ),
        (Completion::Committed(write()), None, &[], applied, 0),
        (unknown(None), row(), &entries, Err("no answer"), 0),
        (unknown(Some(at)), row(), &entries, applied, 3),
        (unknown(Some(at)), None, &entries, unconfirmed, 1),
        (unknown(Some(at)), row(), &[], absent, 2),
        (unknown(Some(at)), row(), &entries[..1], absent, 3),
        (unknown(Some(at)), row(), &moved, absent, 3),
    ];
    for (index, (completion, row, log, expected, reads)) in cases.into_iter().enumerate() {
        let log: Vec<_> = log
            .iter()
            .map(|entry| log_document(entry).unwrap())
            .collect();
        let peer = Peer::start(move |command| {
            let rows = match command.get_str("find").ok()? {
                "agents" => row.iter().cloned().collect(),
                _ => {
                    let id = command.get_document("filter").unwrap().get("_id");
                    let named = log.iter().filter(|entry| entry.get("_id") == id);
                    named.cloned().collect()
                }
            };
            found(command, rows)
        })
        .await;
        let (store, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let answer = restart.finish((store.logs(), &core), completion).await;
        match (answer, expected) {
            (Ok(answer), Ok(expected)) => assert_eq!(answer, expected, "{index}"),
            (Err(SandboxStoreError::Unavailable(detail)), Err(expected)) => {
                assert!(detail.contains(expected), "{index}: {detail}");
            }
            _ => panic!("{index}: another answer"),
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), reads, "{index}");
        for command in &sent {
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "snapshot");
            assert_eq!(concern.get_timestamp("atClusterTime").unwrap(), at);
        }
        if let Some(command) = sent.first() {
            let filter = doc! {
                "_id": "agt_fixture", "status": "ready",
                "agent_settled_operation": &proof.operation,
                "agent_restart_finality": &proof.finality,
                "runtime_attachment": &proof.attachment,
                (SETTLED_RESTART_DISPATCH): &proof.dispatch,
            };
            assert_eq!(steps(&sent)[0], "find agents");
            assert_eq!(command.get_document("filter").unwrap(), &filter);
        }
    }
    let peer =
        Peer::start(|command| command.get_str("find").ok().map(|_| refused("no read"))).await;
    let (store, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
    let answer = restart
        .finish((store.logs(), &core), unknown(Some(at)))
        .await;
    match answer {
        Err(SandboxStoreError::Unavailable(detail)) => {
            assert!(detail.contains("no read"), "{detail}");
        }
        _ => panic!("the failed read is lost"),
    }
}

/// The Agent that the worker has already made ready, and everything that the end of its Restart needs.
#[derive(Clone)]
struct Finished {
    fixture: Fixture,
    open: Option<AgentOpenRequest>,
    next: Agent,
    parents: Option<AgentWorkPublicationParents>,
    readers: LineageReaders,
}

fn finished() -> Finished {
    let mut fixture = fixture();
    let open = next_open(&fixture.agent, 4, Some(CONVERSATION));
    let debt = AgentCleanupDebt::open(open.operation_id.clone(), open.request_sha256.clone());
    fixture.agent.work.cleanup_debt = vec![debt];
    let mut next = fixture.agent.clone();
    next.transition(AgentStatus::Ready, AT.into(), None)
        .unwrap();
    next.conversation.runtime_generation = Some(4);
    next.work.cleanup_debt.clear();
    let parents = AgentWorkPublicationParents {
        sandbox_revision: fixture.sandbox.revision,
        workspace_revision: 1,
        worktree_revision: 1,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    Finished {
        fixture,
        open: Some(open),
        next,
        parents: Some(parents),
        readers: LINEAGE,
    }
}

impl Finished {
    /// The row of this Agent beside its running Restart.
    fn row(&self, agent: &Agent) -> Document {
        let mut row = agent_document(agent).unwrap();
        row.extend(restart_row(&self.fixture.lease, &self.fixture.accepted));
        if let Some(open) = &self.open {
            row.insert(DISPATCH_FIELD, record_bson(open).unwrap());
        }
        row
    }

    /// End the Restart after this Agent was written, and name every write in its order.
    async fn end(&self, written: &Agent, own: Own) -> (Result<(), ApplyError>, Vec<Document>) {
        let lineage = self.fixture.lineage_of(self.row(written));
        let peer = lineage_peer(lineage, doc! {}, own).await;
        let mut session = peer.client.start_session().await.unwrap();
        let current = &self.fixture.agent;
        let row = self.row(current);
        let source = (&peer.store(), self.readers);
        let agents = (&row, current, &self.next);
        let ended = finish(source, agents, self.parents.as_ref(), &mut session).await;
        (ended, writes(&peer))
    }
}

/// A Sandbox that runs an operation of its own.
fn busy(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    let mut sandbox = (LINEAGE.sandbox)(row)?;
    sandbox.hydrate_operation_lease(Some(restarting().1));
    Ok(sandbox)
}

const ENDED: [&str; 4] = [
    "update worktrees",
    "update workspaces",
    "update sandboxes",
    "update agents",
];

#[tokio::test]
async fn a_finished_restart_needs_every_observed_parent() {
    let finished = finished();
    let (ended, sent) = finished.end(&finished.next, None).await;
    assert!(ended.is_ok(), "{:?}", ended.err());
    assert_eq!(steps(&sent), ENDED);
    for command in &sent[..3] {
        let marker = update(command).1.get_document("$set").unwrap();
        let marker: Vec<_> = marker.values().collect();
        assert_eq!(marker, [&Bson::from("running-restart:ready")]);
    }
    let open = finished.open.as_ref().unwrap();
    let (filter, change) = update(&sent[3]);
    let restarted = doc! {
        "_id": "agt_fixture",
        "revision": 12_i64,
        "control_restart_active_v1.operation_id": "running-restart",
        "control_restart_dispatch_v1.operation_id": &open.operation_id,
        "control_restart_dispatch_v1.request_sha256": &open.request_sha256,
    };
    assert_eq!(filter, &restarted);
    let written = doc! {
        "$set": {(CONNECTION_FIELD): record_bson(open).unwrap()},
        "$unset": {"control_restart_active_v1": "", "control_restart_dispatch_v1": ""},
    };
    assert_eq!(change, &written);

    let changes: [(&str, fn(&mut Finished)); 15] = [
        ("no parents", |other| other.parents = None),
        ("no open", |other| {
            other.open = None;
            other.fixture.agent.work.cleanup_debt.clear();
        }),
        ("rejected parents", |other| {
            other.parents.as_mut().unwrap().lineage = AgentWorkPublicationLineage::Rejected {
                workspace_foreign: false,
            };
        }),
        ("foreign workspace", |other| {
            other.parents.as_mut().unwrap().lineage = AgentWorkPublicationLineage::Rejected {
                workspace_foreign: true,
            };
        }),
        ("sandbox revision", |other| {
            other.parents.as_mut().unwrap().sandbox_revision += 1;
        }),
        ("workspace revision", |other| {
            other.parents.as_mut().unwrap().workspace_revision += 1;
        }),
        ("worktree revision", |other| {
            other.parents.as_mut().unwrap().worktree_revision += 1;
        }),
        ("another worktree", |other| {
            other.fixture.source().worktree_revision = 2;
        }),
        ("sandbox", |other| {
            other.fixture.sandbox.status = SandboxStatus::Reviving;
        }),
        ("workspace", |other| {
            other.fixture.workspace.status = WorkspaceStatus::Removing;
        }),
        ("worktree", |other| {
            other.fixture.worktree.status = WorktreeStatus::Creating;
        }),
        ("busy sandbox", |other| other.readers.sandbox = busy),
        ("checkpoint", |other| {
            other.fixture.sandbox.lifecycle.checkpoint_capture =
                capturing().lifecycle.checkpoint_capture;
        }),
        ("credential", |other| {
            other.fixture.sandbox.credential.delivered = false;
        }),
        ("boot", |other| {
            let runtime = other.fixture.sandbox.runtime.as_mut().unwrap();
            runtime.boot_id = Some("f".repeat(32));
        }),
    ];
    let refused = |name: &str, ended: Result<(), ApplyError>, sent: Vec<Document>| {
        let conflict = matches!(ended, Err(ApplyError::Domain(SandboxStoreError::Conflict)));
        assert!(conflict, "{name}");
        assert!(sent.is_empty(), "{name}");
    };
    for (name, change) in changes {
        let mut other = finished.clone();
        change(&mut other);
        let (ended, sent) = other.end(&other.next, None).await;
        refused(name, ended, sent);
    }
    let mut written = finished.next.clone();
    written.updated_at = "2026-12-31T00:02:00Z".into();
    let (ended, sent) = finished.end(&written, None).await;
    refused("another written agent", ended, sent);
    // Another change of the status reads and writes nothing, even without its parents.
    let mut other = finished.clone();
    other.parents = None;
    other.next = other.fixture.agent.clone();
    let (ended, sent) = other.end(&other.next, None).await;
    assert!(ended.is_ok() && sent.is_empty());
}

#[tokio::test]
async fn a_lost_or_failed_write_keeps_the_restart() {
    let finished = finished();
    for index in 0..ENDED.len() {
        let own = Some((ENDED[index], 0, missed()));
        let (ended, sent) = finished.end(&finished.next, own).await;
        let conflict = matches!(ended, Err(ApplyError::Domain(SandboxStoreError::Conflict)));
        assert!(conflict, "{index}");
        assert_eq!(steps(&sent), ENDED[..=index], "{index}");
        let own = Some((ENDED[index], 0, refused("no write")));
        let (ended, sent) = finished.end(&finished.next, own).await;
        let Err(ApplyError::Driver(error)) = ended else {
            panic!("{index}: the driver error is lost");
        };
        assert!(error.to_string().contains("no write"), "{index}: {error}");
        assert_eq!(steps(&sent), ENDED[..=index], "{index}");
    }
}

#[test]
fn each_lineage_error_keeps_its_category() {
    for error in every_control_error() {
        let name = format!("{error:?}");
        let answer = lineage_refusal(LineageError::Domain(error));
        let conflict = matches!(answer, ApplyError::Domain(SandboxStoreError::Conflict));
        assert!(conflict, "{name}");
    }
    let answer = lineage_refusal(LineageError::ReceiptCorrupt("receipt".into()));
    match answer {
        ApplyError::Domain(SandboxStoreError::Corrupt(detail)) => assert_eq!(detail, "receipt"),
        _ => panic!("the damaged receipt is lost"),
    }
    match lineage_refusal(LineageError::Driver(super::store_errors::driver_error(
        "no answer",
    ))) {
        ApplyError::Driver(error) => assert!(error.to_string().contains("no answer")),
        _ => panic!("the driver error is lost"),
    }
}

#[test]
fn two_effects_share_one_authority_only_with_every_part() {
    let origin = EffectOrigin {
        fence: 8,
        sandbox: "sandbox",
        generation: 12,
        home: "home",
        boot: "boot",
        workspace: Some("workspace"),
    };
    let other = "other";
    assert!(same_origin(&origin, &origin));
    let unnamed = EffectOrigin {
        workspace: None,
        ..origin
    };
    assert!(same_origin(&unnamed, &unnamed));
    for changed in [
        EffectOrigin { fence: 7, ..origin },
        EffectOrigin {
            sandbox: other,
            ..origin
        },
        EffectOrigin {
            generation: 13,
            ..origin
        },
        EffectOrigin {
            home: other,
            ..origin
        },
        EffectOrigin {
            boot: other,
            ..origin
        },
        EffectOrigin {
            workspace: Some(other),
            ..origin
        },
        unnamed,
    ] {
        assert!(!same_origin(&origin, &changed), "{changed:?}");
        assert!(!same_origin(&changed, &origin), "{changed:?}");
    }
}

#[test]
fn a_restart_is_published_only_under_ready_parents() {
    let agent = ReopenedAgent {
        id: "agent",
        workspace: "workspace",
        conversation: Some(CONVERSATION),
        stop: None,
        active_turn: None,
    };
    let sandboxes = [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ];
    let workspaces = [
        WorkspaceStatus::Preparing,
        WorkspaceStatus::Ready,
        WorkspaceStatus::Removing,
        WorkspaceStatus::Failed,
        WorkspaceStatus::Removed,
    ];
    let worktrees = [
        WorktreeStatus::Creating,
        WorktreeStatus::Ready,
        WorktreeStatus::Failed,
        WorktreeStatus::Removing,
        WorktreeStatus::Removed,
    ];
    for sandbox in sandboxes {
        for workspace in workspaces {
            for worktree in worktrees {
                let parents = ReopenParents {
                    sandbox,
                    workspace,
                    worktree,
                    worktree_revision: 1,
                };
                let ready = sandbox == SandboxStatus::Active
                    && workspace == WorkspaceStatus::Ready
                    && worktree == WorktreeStatus::Ready;
                assert_eq!(
                    restart_idle(true, &agent, &parents, 1),
                    ready,
                    "{parents:?}"
                );
            }
        }
    }
    let parents = ReopenParents {
        sandbox: SandboxStatus::Active,
        workspace: WorkspaceStatus::Ready,
        worktree: WorktreeStatus::Ready,
        worktree_revision: 1,
    };
    let stopping = ReopenedAgent {
        stop: Some("owner"),
        ..agent
    };
    let working = ReopenedAgent {
        active_turn: Some(1),
        ..agent
    };
    assert!(!restart_idle(false, &agent, &parents, 1));
    assert!(!restart_idle(true, &agent, &parents, 2));
    assert!(!restart_idle(true, &stopping, &parents, 1));
    assert!(!restart_idle(true, &working, &parents, 1));
}

#[test]
fn each_step_of_a_reopened_agent_has_its_own_answer() {
    assert!(restart_publishable(true, 9, 9, Some(5), Some(5)));
    assert!(restart_publishable(true, 8, 9, Some(5), Some(6)));
    assert!(!restart_publishable(false, 9, 9, Some(5), Some(5)));
    assert!(!restart_publishable(true, 10, 9, Some(5), Some(5)));
    assert!(!restart_publishable(true, 9, 9, Some(5), Some(4)));
    assert!(!restart_publishable(true, 9, 9, None, Some(5)));
    assert!(!restart_publishable(true, 9, 9, Some(5), None));

    assert_eq!(ready_entries(0), Some((1, 2)));
    assert_eq!(ready_entries(2), Some((3, 4)));
    let full = u64::MAX;
    assert_eq!(ready_entries(full - 2), Some((full - 1, full)));
    assert_eq!(ready_entries(full - 1), None);
    assert_eq!(ready_entries(full), None);

    for current in STATUSES {
        for next in STATUSES {
            let finishes = current == AgentStatus::Restarting && next == AgentStatus::Ready;
            assert_eq!(finishes_restart(current, next), finishes);
        }
    }

    let guards = |parent, checkout| RestartReadyGuards { parent, checkout };
    let foreign = JudgedLineage::Rejected {
        workspace_foreign: true,
    };
    let rejected = JudgedLineage::Rejected {
        workspace_foreign: false,
    };
    for (lineage, parent, checkout) in [
        (foreign, true, true),
        (rejected, true, true),
        (JudgedLineage::Authorized, false, true),
        (JudgedLineage::Authorized, true, false),
    ] {
        let unread = || -> bool { panic!("a refused parent asks nothing more") };
        let guards = guards(parent, checkout);
        assert!(!finished_parents_hold(lineage, &guards, unread, unread));
    }
    let authorized = JudgedLineage::Authorized;
    for (written, retained) in [(true, true), (true, false), (false, true), (false, false)] {
        let held = finished_parents_hold(authorized, &guards(true, true), || written, || retained);
        assert_eq!(held, written && retained);
    }
}
