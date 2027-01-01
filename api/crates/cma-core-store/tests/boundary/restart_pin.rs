//! The pinned effect of a running Restart, with real rows, leases, digests and transactions.
use super::{
    agent_reuse::fixture,
    credit_check::{standing, CHECKED},
    history_log::HistoryLog,
    mongo_peer::{found, Peer},
    owner_stop::{conflict, fence_effect, lineage_peer, missed, refused, steps, update, Own},
    restart_ready,
    store_errors::driver_error,
};
use cma_core_store::{
    agent_control_attempt::{rules, Body, BodyError, Completion},
    agent_control_transaction::{
        insert_renewed_lease_filter,
        restart_pin::{
            finish, rules::*, running_source, CheckEffectCredit, PinSteps, PinnedWrite, RestartPin,
        },
    },
    agent_log_segments::transaction_scope::TransactionScope,
    agent_restart_dispatch::{PinnedRestartDispatch, PINNED_RESTART_DISPATCH},
    agent_restart_predecessor::{ACTIVE_RESTART_FIELD, FIELD},
    guarded::lifecycle_admission_filter,
};
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    store::SandboxStoreError,
    Agent, AgentStopReason,
};
use layer3_adapter::{wire::v4::RestartAgentRequest, AgentOpenRequest, AgentSlot, RuntimeOptions};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

/// Every command of a pinned effect: its fence, its owner, its row and its write.
const COMMANDS: [&str; 4] = [
    "find agents",
    "insert fences",
    "find agents",
    "update agents",
];

/// A restarting Agent, its lease, and the effect that the worker wants to send.
#[derive(Clone)]
struct Case {
    base: restart_ready::Fixture,
    request: RestartAgentRequest,
    attachment: AgentOpenRequest,
}

fn case() -> Case {
    let mut base = restart_ready::fixture();
    base.agent.work.cleanup_debt.clear();
    let dispatch = &base.dispatch;
    let provenance = dispatch.provenance.clone();
    Case {
        request: RestartAgentRequest::new_v4(9, dispatch.payload.clone(), provenance),
        attachment: dispatch.attachment.clone(),
        base,
    }
}

fn nothing() -> Document {
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": "peer_fixture.agents", "firstBatch": []}}
}

type Written = Result<Body<(), PinnedWrite>, BodyError>;

impl Case {
    fn pin(&self) -> Result<RestartPin<'_>, SandboxStoreError> {
        let base = &self.base;
        RestartPin::admitted(&base.agent, &base.lease, &self.request, &self.attachment)
    }

    /// The row of the Agent before an effect is pinned.
    fn unpinned(&self) -> Document {
        let mut row = self.base.row();
        row.remove(PINNED_RESTART_DISPATCH);
        row
    }

    /// Pin the effect on this row, and name every command.
    async fn write(&self, row: Document, own: Own) -> (Written, Vec<Document>) {
        self.write_judged(row, own, |_, _, _| Box::pin(async { Ok(()) }))
            .await
    }

    /// The same under this standing of the owner.
    async fn write_judged(
        &self,
        row: Document,
        own: Own,
        check_credit: CheckEffectCredit<HistoryLog>,
    ) -> (Written, Vec<Document>) {
        let peer = lineage_peer([row, doc! {}, doc! {}, doc! {}], doc! {}, own).await;
        let (log, core) = (HistoryLog::new(&peer, Ok(vec![])), peer.store());
        let mut session = peer.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let pin = self.pin().unwrap();
        let steps = PinSteps {
            fence_effect,
            check_credit,
        };
        let written = pin.write((&log, &core), &steps, scope).await;
        (written, peer.sent())
    }

    async fn pinned(&self, row: Document) -> PinnedWrite {
        match self.write(row, None).await.0 {
            Ok(Body::Write(write)) => write,
            _ => panic!("the effect is not pinned"),
        }
    }

    /// The row that the store asks for, without the times of a new effect.
    fn running(&self) -> (Document, Document) {
        let mut filter = doc! {
            "_id": "agt_fixture", "revision": 11_i64, "status": "restarting", "owner": "owner",
            "op_lease.lease_until_ms": {"$type": ["long", "int"]},
        };
        let renewed = insert_renewed_lease_filter(&mut filter, &self.base.lease).unwrap();
        (filter, renewed)
    }

    /// The row before the end of its lease, and four seconds before its deadline.
    fn live(&self) -> Document {
        let (mut filter, renewed) = self.running();
        filter.insert(
            "$expr",
            doc! {"$and": [
                renewed,
                {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$gt": [
                    self.base.lease.deadline_at_ms - 4_000_i64,
                    {"$toLong": "$$NOW"},
                ]},
            ]},
        );
        filter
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

/// Require one majority read of the Agent with this filter and these fields.
fn read_once(peer: &Peer, filter: &Document, fields: &Document) {
    let sent = peer.sent();
    assert_eq!(steps(&sent), ["find agents"]);
    assert_eq!(sent[0].get_document("filter").unwrap(), filter);
    assert_eq!(sent[0].get_document("projection").unwrap(), fields);
    let concern = sent[0].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");
}

fn unavailable<T>(answer: Result<T, SandboxStoreError>, text: &str) {
    match answer {
        Err(SandboxStoreError::Unavailable(detail)) => assert!(detail.contains(text), "{detail}"),
        _ => panic!("another answer than {text}"),
    }
}

fn corrupt<T>(answer: Result<T, SandboxStoreError>, text: &str) {
    match answer {
        Err(SandboxStoreError::Corrupt(detail)) => assert!(detail.contains(text), "{detail}"),
        _ => panic!("another answer than {text}"),
    }
}

fn unknown<W>(write: W) -> Completion<(), W> {
    Completion::Unknown {
        write,
        error: driver_error("no answer"),
        operation_time: None,
    }
}

/// The same attachment for another Agent or another conversation.
fn attachment(slot: &str, conversation: &str, effect: &str) -> AgentOpenRequest {
    let options = RuntimeOptions {
        slot: AgentSlot::new(slot),
        ..RuntimeOptions::default()
    };
    AgentOpenRequest::new(effect, options, Some(conversation.into()))
}

#[test]
fn only_the_request_of_an_executing_restart_is_pinned() {
    let case = case();
    assert!(case.pin().is_ok());
    type Change = fn(&mut Case);
    let changes: [(&str, Change); 8] = [
        ("Stop", |case| {
            case.base.lease.op_kind = MajorOpKind::StopAgent
        }),
        ("rollback", |case| {
            case.base.lease.phase = OpExecPhase::FencingRollback
        }),
        ("earlier authority", |case| case.request.authority_fence = 8),
        ("later authority", |case| case.request.authority_fence = 10),
        ("payload", |case| {
            case.request.request.agent.agent_id = AgentSlot::new("agt_other")
        }),
        ("attachment", |case| {
            case.attachment.options.slot = AgentSlot::new("agt_other")
        }),
        ("payload and attachment", |case| {
            case.request.request.agent.agent_id = AgentSlot::new("agt_other");
            case.attachment.options.slot = AgentSlot::new("agt_other");
        }),
        ("no origin", |case| case.request.provenance = None),
    ];
    for (name, change) in changes {
        let mut other = case.clone();
        change(&mut other);
        assert!(conflict(other.pin().map(|_| ())), "{name}");
    }
}

#[tokio::test]
async fn the_effect_of_a_running_restart_is_pinned_once() {
    let case = case();
    let new = case.base.dispatch.clone();
    // An effect of the member before this one, with another payload and the stream before it.
    let mut earlier = new.clone();
    earlier.write_fence = 8;
    earlier.stream_id = Some(uuid::Uuid::from_u128(7));
    earlier.payload.agent.cwd = "/home/cma/earlier".into();
    earlier.payload_sha256 = layer2_core::profiles::content_digest(&earlier.payload).unwrap();
    let mut repeated = case.unpinned();
    repeated.insert(PINNED_RESTART_DISPATCH, record_bson(&earlier).unwrap());
    let kept = PinnedRestartDispatch {
        write_fence: 9,
        stream_id: None,
        ..earlier
    };
    for (row, expected) in [(case.unpinned(), new), (repeated, kept)] {
        let (written, sent) = case.write(row, None).await;
        assert_eq!(steps(&sent), COMMANDS);
        let live = case.live();
        assert_eq!(sent[2].get_document("filter").unwrap(), &live);
        let mut predicate = live;
        predicate.remove("_id");
        predicate.remove("status");
        let named = lifecycle_admission_filter("agt_fixture", Some(9), "restarting", predicate);
        let (filter, change) = update(&sent[3]);
        assert_eq!(filter, &named.unwrap());
        let stored = record_bson(&expected).unwrap();
        assert_eq!(change, &doc! {"$set": {(PINNED_RESTART_DISPATCH): stored}});
        let Ok(Body::Write(write)) = written else {
            panic!("the effect is not pinned");
        };
        let peer = reading(Err("no read")).await;
        let answer = finish(&peer.store(), Completion::Committed(write)).await;
        assert_eq!(answer.unwrap(), Some(expected));
        assert!(peer.sent().is_empty());
    }
}

/// Read the standing of the Agent's owner in the session of the pin. A stored row restricts the owner.
fn judge<'a>(
    log: &'a HistoryLog,
    agent: &'a Agent,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), BodyError>> {
    Box::pin(async move {
        let owner = doc! {"_id": agent.owner.as_str()};
        let credit = fixture(log, "credit");
        let row = credit.find_one(owner);
        match row.session(session).await? {
            Some(_) => Err(SandboxStoreError::CreditRestricted.into()),
            None => Ok(()),
        }
    })
}

#[tokio::test]
async fn a_first_effect_needs_the_credit_of_its_owner() {
    let case = case();
    let answer = |reply| Some((CHECKED, 0, reply));
    let judged = [&COMMANDS[..3], &[CHECKED]].concat();
    let own = answer(standing(CHECKED, false));
    let (written, sent) = case.write_judged(case.unpinned(), own, judge).await;
    assert!(matches!(written, Ok(Body::Write(_))));
    assert_eq!(steps(&sent), [&judged[..], &COMMANDS[3..]].concat());
    assert_eq!(
        sent[3].get_document("filter").unwrap()["_id"],
        "owner".into()
    );

    let own = answer(standing(CHECKED, true));
    let (written, sent) = case.write_judged(case.unpinned(), own, judge).await;
    assert!(matches!(
        written,
        Err(BodyError::Domain(SandboxStoreError::CreditRestricted))
    ));
    assert_eq!(steps(&sent), judged);
    let own = answer(refused("no standing"));
    let (written, sent) = case.write_judged(case.unpinned(), own, judge).await;
    assert!(
        matches!(written, Err(BodyError::Driver(error)) if error.to_string().contains("no standing"))
    );
    assert_eq!(steps(&sent), judged);

    // An effect that is stored already goes on without asking again.
    let own = answer(standing(CHECKED, true));
    let (written, sent) = case.write_judged(case.base.row(), own, judge).await;
    assert!(matches!(written, Ok(Body::Write(_))));
    assert_eq!(steps(&sent), COMMANDS);

    let mut malformed = case.unpinned();
    malformed.insert(PINNED_RESTART_DISPATCH, "not an effect");
    let own = answer(standing(CHECKED, true));
    let (written, sent) = case.write_judged(malformed, own, judge).await;
    assert!(matches!(
        written,
        Err(BodyError::Domain(SandboxStoreError::Corrupt(_)))
    ));
    assert_eq!(steps(&sent), COMMANDS[..3]);
}

#[tokio::test]
async fn an_effect_of_another_restart_or_runtime_is_refused() {
    let case = case();
    type Change = fn(&mut Case);
    let store = |row: &mut Document, change: fn(&mut PinnedRestartDispatch)| {
        let mut dispatch = restart_ready::fixture().dispatch;
        change(&mut dispatch);
        row.insert(PINNED_RESTART_DISPATCH, record_bson(&dispatch).unwrap());
    };
    let changes: [(&str, Change); 9] = [
        ("generation", |case| {
            case.request.provenance.as_mut().unwrap().runtime.generation += 1
        }),
        ("sandbox", |case| {
            case.request.provenance.as_mut().unwrap().runtime.sandbox_id = "sbx_other".into()
        }),
        ("home", |case| {
            let runtime = &mut case.request.provenance.as_mut().unwrap().runtime;
            runtime.home_identity = "z".repeat(43)
        }),
        ("boot", |case| {
            case.request.provenance.as_mut().unwrap().runtime.boot_id = "f".repeat(32)
        }),
        ("resume", |case| {
            let effect = case.attachment.operation_id.clone();
            case.attachment = attachment("agt_fixture", "other-conversation", &effect);
        }),
        ("effect", |case| {
            case.attachment = attachment("agt_fixture", "kept-conversation", "other")
        }),
        ("payload effect", |case| {
            case.request.request.rt_op_id = "other".into()
        }),
        ("origin", |case| {
            case.request.provenance.as_mut().unwrap().originating_fence = 7
        }),
        ("stopping Agent", |case| {
            case.base.agent.requested_stop_reason = Some(AgentStopReason::Owner)
        }),
    ];
    for (name, change) in changes {
        let (mut other, row) = (case.clone(), case.unpinned());
        change(&mut other);
        let (written, sent) = other.write(row, None).await;
        let refused = matches!(written, Err(BodyError::Domain(SandboxStoreError::Conflict)));
        assert!(refused, "{name}");
        assert_eq!(steps(&sent), COMMANDS[..3], "{name}");
    }

    // The stored effect of another operation, or under another authority, is not sent again.
    let stored: [(&str, fn(&mut PinnedRestartDispatch)); 4] = [
        ("operation", |stored| stored.operation_id = "other".into()),
        ("later fence", |stored| stored.write_fence = 10),
        ("workspace", |stored| {
            stored.provenance.workspace_id = Some("wks_other".into())
        }),
        ("digest", |stored| stored.payload_sha256 = "0".repeat(64)),
    ];
    for (name, change) in stored {
        let mut row = case.unpinned();
        store(&mut row, change);
        let (written, sent) = case.write(row, None).await;
        let refused = matches!(written, Err(BodyError::Domain(SandboxStoreError::Conflict)));
        assert!(refused, "{name}");
        assert_eq!(steps(&sent), COMMANDS[..3], "{name}");
    }

    let mut sourceless = case.clone();
    sourceless.base.accepted.source = None;
    let mut row = case.unpinned();
    let accepted = record_bson(&sourceless.base.accepted).unwrap();
    row.insert(ACTIVE_RESTART_FIELD, accepted);
    let mut unreadable = case.unpinned();
    unreadable.insert(PINNED_RESTART_DISPATCH, "no effect");
    for (row, text) in [(row, "restart"), (unreadable, "")] {
        let (written, sent) = case.write(row, None).await;
        match written {
            Err(BodyError::Domain(error)) => corrupt::<()>(Err(error), text),
            _ => panic!("the damaged row is accepted: {text}"),
        }
        assert_eq!(steps(&sent), COMMANDS[..3]);
    }
}

#[tokio::test]
async fn a_lost_fence_row_or_write_pins_nothing() {
    let case = case();
    for fence in [8_i64, 10] {
        let mut row = case.unpinned();
        let lease = row.get_document_mut("op_lease").unwrap();
        lease.insert("op_fence", fence);
        let (written, sent) = case.write(row, None).await;
        assert!(matches!(written, Ok(Body::Unchanged(()))), "{fence}");
        assert_eq!(steps(&sent), COMMANDS[..1], "{fence}");
    }
    let (written, sent) = case
        .write(case.unpinned(), Some(("find agents", 1, nothing())))
        .await;
    assert!(matches!(written, Ok(Body::Unchanged(()))));
    assert_eq!(steps(&sent), COMMANDS[..3]);
    let (written, sent) = case
        .write(case.unpinned(), Some(("update agents", 0, missed())))
        .await;
    assert!(matches!(written, Ok(Body::Unchanged(()))));
    // The store reads the fence once more to name the reason.
    assert_eq!(steps(&sent)[..4], COMMANDS);
    assert_eq!(steps(&sent)[4..], ["find agents"]);

    for (index, (name, before)) in [
        ("find agents", 0),
        ("insert fences", 0),
        ("find agents", 1),
        ("update agents", 0),
    ]
    .into_iter()
    .enumerate()
    {
        let own = Some((name, before, refused("no answer")));
        let (written, sent) = case.write(case.unpinned(), own).await;
        let (fence, error) = match written {
            Err(BodyError::Fence(error)) => (true, error),
            Err(BodyError::Driver(error)) => (false, error),
            _ => panic!("{index}: the driver error is lost"),
        };
        assert_eq!(fence, index == 1, "{index}");
        assert!(error.to_string().contains("no answer"), "{index}: {error}");
        assert_eq!(steps(&sent), COMMANDS[..=index], "{index}");
    }
}

#[tokio::test]
async fn an_effect_without_an_answer_is_read_back() {
    let case = case();
    let peer = reading(Err("no read")).await;
    let core = peer.store();
    let unchanged = finish(&core, Completion::Unchanged(())).await;
    assert_eq!(unchanged.unwrap(), None);
    assert!(peer.sent().is_empty());

    let expected = case.base.dispatch.clone();
    let mut filter = case.live();
    filter.insert(PINNED_RESTART_DISPATCH, record_bson(&expected).unwrap());
    let peer = reading(Ok(Some(doc! {"_id": "agt_fixture"}))).await;
    let write = case.pinned(case.unpinned()).await;
    let answer = finish(&peer.store(), unknown(write)).await;
    assert_eq!(answer.unwrap(), Some(expected));
    read_once(&peer, &filter, &doc! {"_id": 1});

    // Without the row the caller gets the error of the commit, not one of the read.
    for (row, text) in [(Ok(None), "no answer"), (Err("no read"), "no read")] {
        let peer = reading(row).await;
        let write = case.pinned(case.unpinned()).await;
        unavailable(finish(&peer.store(), unknown(write)).await, text);
        read_once(&peer, &filter, &doc! {"_id": 1});
    }
}

#[tokio::test]
async fn the_source_of_a_running_restart_is_read_once() {
    let case = case();
    let (agent, lease) = (&case.base.agent, &case.base.lease);
    let row = case.unpinned();
    let (mut filter, renewed) = case.running();
    filter.insert("$expr", renewed);
    let fields = doc! {(ACTIVE_RESTART_FIELD): 1, (FIELD): 1};
    let peer = reading(Ok(Some(row.clone()))).await;
    let source = running_source(&peer.store(), agent, lease).await.unwrap();
    assert_eq!(Some(&source), case.base.accepted.source.as_ref());
    read_once(&peer, &filter, &fields);

    let without = |field: &str| {
        let mut row = row.clone();
        row.remove(field);
        Some(row)
    };
    for (name, row) in [
        ("no row", None),
        ("no acceptance", without(ACTIVE_RESTART_FIELD)),
        ("no predecessor", without(FIELD)),
    ] {
        let peer = reading(Ok(row)).await;
        let source = running_source(&peer.store(), agent, lease).await;
        assert!(conflict(source), "{name}");
        read_once(&peer, &filter, &fields);
    }
    let mut other = lease.clone();
    other.op_id = "other-restart".into();
    let peer = reading(Ok(Some(row.clone()))).await;
    assert!(conflict(running_source(&peer.store(), agent, &other).await));

    let mut damaged = row.clone();
    damaged.insert(ACTIVE_RESTART_FIELD, "no acceptance");
    let peer = reading(Ok(Some(damaged))).await;
    corrupt(running_source(&peer.store(), agent, lease).await, "");
    let peer = reading(Err("no read")).await;
    unavailable(running_source(&peer.store(), agent, lease).await, "no read");
}

#[tokio::test]
async fn a_revision_beyond_the_signed_range_is_named() {
    let mut case = case();
    let row = case.unpinned();
    case.base.agent.revision = i64::MAX as u64 + 1;
    let (written, sent) = case.write(row, None).await;
    match written {
        Err(BodyError::Domain(error)) => corrupt::<()>(Err(error), "Restart Agent revision"),
        _ => panic!("the revision is accepted"),
    }
    assert_eq!(steps(&sent), COMMANDS[..2]);
    let peer = reading(Err("no read")).await;
    let source = running_source(&peer.store(), &case.base.agent, &case.base.lease).await;
    match source {
        Err(SandboxStoreError::Corrupt(text)) => {
            assert!(
                text.contains("Agent revision") && !text.contains("Restart"),
                "{text}"
            );
        }
        _ => panic!("the revision is accepted"),
    }
    assert!(peer.sent().is_empty());
}

#[test]
fn each_choice_around_a_pinned_effect_has_its_own_answer() {
    let source = EffectRuntime {
        sandbox: "sandbox",
        generation: 3,
        home: "home",
        boot: "boot",
    };
    assert!(same_runtime(&source, &source));
    for other in [
        EffectRuntime {
            sandbox: "other",
            ..source
        },
        EffectRuntime {
            generation: 4,
            ..source
        },
        EffectRuntime {
            home: "other",
            ..source
        },
        EffectRuntime {
            boot: "other",
            ..source
        },
    ] {
        assert!(!same_runtime(&other, &source), "{other:?}");
        assert!(!same_runtime(&source, &other), "{other:?}");
    }
    let unanswered = |operation_time| rules::Completion::Unknown {
        write: 'w',
        error: 'e',
        operation_time,
    };
    let read_back = PinEnd::ReadBack {
        write: 'w',
        error: 'e',
    };
    for (completion, end) in [
        (rules::Completion::Unchanged(()), PinEnd::Unpinned),
        (rules::Completion::Committed('w'), PinEnd::Pinned('w')),
        (unanswered(Some(9)), read_back),
    ] {
        assert_eq!(pin_end(completion), end);
    }
    let read_back = PinEnd::ReadBack {
        write: 'w',
        error: 'e',
    };
    assert_eq!(pin_end(unanswered(None)), read_back);
}
