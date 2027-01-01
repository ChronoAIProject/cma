use super::{
    agent_startup_application::{claimed_rows, hold_steps},
    agent_startup_projection::{expected, sent, started, starting, steps, Rows, StartedStore},
    startup_open_codec::payload,
};
use cma_core_store::{
    agent_log_segments::{
        startup_failure::{
            attempt::rules::with_value,
            claim::{StartupCustody, StartupHierarchy},
            projection::classification::ApplyError,
            reservation::{rules::*, STARTUP_HOLD},
        },
        transaction_scope::TransactionScope,
    },
    sandbox_storage::agent_records::agent_document,
    startup_open::{RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL},
};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, QuiescenceTarget};
use layer2_core::{
    profiles::content_digest,
    sandbox::{
        lifecycle::OpExecPhase,
        store::{AgentStartupClaim, SandboxStoreError},
        AgentLogEntry,
    },
};
use layer3_adapter::wire::v4::MutationProvenance;
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) const PURGE: &str = "startup_purge_reservation";

/// An operation that answers as current this often and counts how often it is asked.
pub(super) struct Looks {
    current: usize,
    asked: AtomicUsize,
}

impl Looks {
    pub(super) fn current(current: usize) -> Self {
        let asked = AtomicUsize::new(0);
        Self { current, asked }
    }

    pub(super) fn look(&self) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst) < self.current
    }

    pub(super) fn count(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

pub(super) fn custody<'a>(
    claim: &'a AgentStartupClaim,
    context: &'a OperationContext,
) -> StartupCustody<'a> {
    StartupCustody {
        claim,
        context,
        scope_is_current: &|| true,
    }
}

fn corrupt<T>(result: Result<T, ApplyError>) -> String {
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) => text,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("accepted"),
    }
}

/// The stored Open request of this claim with the receiver of its operation.
fn pinned(claim: &AgentStartupClaim, context: &OperationContext) -> Document {
    let receiver = custody(claim, context).purge_plan().unwrap().provenance;
    doc! {
        "startup_open_payload": serialize_to_bson(&payload(claim)).unwrap(),
        "startup_open_provenance": serialize_to_bson(&receiver).unwrap(),
    }
}

#[test]
fn an_open_request_is_stored_with_its_receiver() {
    let none: OpenPin<'_, u8, u8> = open_pin(None, None);
    assert_eq!(none, OpenPin::None);
    assert_eq!(open_pin(Some(&1), Some(&2)), OpenPin::Stored(&1, &2));
    assert_eq!(open_pin(Some(&1), None::<&u8>), OpenPin::Incomplete);
    assert_eq!(open_pin(None::<&u8>, Some(&2)), OpenPin::Incomplete);

    let (claim, context, _) = starting();
    let custody = custody(&claim, &context);
    let reservation = custody.reservation().unwrap();
    let digest = |row: &Document| {
        let bound = custody.bind_open_pin(row, &reservation).unwrap();
        bound.get("open_payload_sha256").unwrap().clone()
    };
    let row = pinned(&claim, &context);
    assert_eq!(digest(&doc! {}), Bson::Null);
    let own = content_digest(&payload(&claim)).unwrap();
    assert_eq!(digest(&row), Bson::String(own));
    for field in ["startup_open_payload", "startup_open_provenance"] {
        let mut half = row.clone();
        half.remove(field);
        let refused = corrupt(custody.bind_open_pin(&half, &reservation));
        assert_eq!(refused, "Agent Open pin is incomplete", "{field}");
    }

    // What the startup found before its Open is recorded beside it, even an empty refusal.
    let stored = doc! {
        SKILL_FAILURE: "missing", WORKTREE_REFUSAL: Bson::Null,
        "record": {"work": {"resolved_skills": ["skill"]}}, "other": 1_i32,
    };
    let mut recorded = reservation.clone();
    recorded.extend(doc! {
        "open_payload_sha256": Bson::Null, RESOLVED_SKILLS: ["skill"],
        SKILL_FAILURE: "missing", WORKTREE_REFUSAL: Bson::Null,
    });
    let bound = custody.bind_open_pin(&stored, &reservation).unwrap();
    assert_eq!(bound, recorded);
}

#[test]
fn a_reservation_names_its_receiver_and_the_next_fence() {
    let (claim, context, _) = starting();
    let plan = custody(&claim, &context).purge_plan().unwrap();
    assert_eq!(plan.authority_fence, 2);
    assert_eq!(plan.open_payload_sha256, None);
    assert_eq!(plan.provenance.originating_fence, 1);
    assert_eq!(plan.provenance.runtime.generation, 12);
    let boot = "0123456789abcdef0123456789abcdef";
    assert_eq!(plan.provenance.runtime.boot_id, boot);
    let workspace = plan.provenance.workspace_id.clone();
    assert_eq!(workspace.as_deref(), Some("wks_fixture"));
    let key = |name| context.keys().supervisor_operation_key(name).to_string();
    assert_eq!(
        custody(&claim, &context).reservation().unwrap(),
        doc! {
            "operation_id": "start-test", "originating_fence": 1_i64, "write_fence": 1_i64,
            "authority_fence": 2_i64, "receiver_epoch": 4_i64,
            "action_key": context.quiescence_key().as_str(), "runtime_id": "runtime-abc",
            "open_receiver": serialize_to_bson(&plan.provenance).unwrap(),
            "open_action_key": key("open_agent_complete"), "slot": "agt_fixture",
        }
    );

    let refusal = |change: fn(&mut AgentStartupClaim, &mut OperationContext)| {
        let (mut claim, mut context) = (claim.clone(), context.clone());
        change(&mut claim, &mut context);
        corrupt(custody(&claim, &context).purge_plan())
    };
    assert_eq!(
        refusal(|_, context| context.lease.op_fence = u64::MAX),
        "Purge fence overflow"
    );
    assert_eq!(
        refusal(|claim, _| claim.sandbox.lifecycle.home = None),
        "Agent rollback requires its original home"
    );
    let mut runtime = context.clone();
    runtime.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-abc".into(),
        boot_id: "0123456789abcdef0123456789abcdef".into(),
        home_identity: "home_test".into(),
    };
    for refused in [
        corrupt(custody(&claim, &runtime).purge_plan()),
        corrupt(custody(&claim, &runtime).reservation()),
    ] {
        assert_eq!(refused, "Agent rollback requires a slot target");
    }
}

/// One startup whose row stores its live lease and its Open request.
pub(super) struct Reserving {
    pub(super) claim: AgentStartupClaim,
    pub(super) context: OperationContext,
    pub(super) row: Document,
    pub(super) created: AgentLogEntry,
}

pub(super) fn reserving() -> Reserving {
    let (claim, context, created) = starting();
    let mut row = agent_document(&claim.agent).unwrap();
    row.insert("op_lease", serialize_to_bson(&context.lease).unwrap());
    row.extend(pinned(&claim, &context));
    Reserving {
        claim,
        context,
        row,
        created,
    }
}

impl Reserving {
    pub(super) fn parents(&self) -> StartupHierarchy {
        let claim = &self.claim;
        StartupHierarchy {
            sandbox: claim.sandbox.clone(),
            sandbox_fence: claim.sandbox_fence,
            workspace: claim.workspace.clone(),
            workspace_fence: claim.workspace_fence,
            worktree: claim.worktree.clone(),
        }
    }
}

#[test]
fn a_purge_ends_only_its_own_open() {
    let same = |stored: &u8, claimed: &u8| stored == claimed;
    let own = OpenTarget {
        key: Some("key"),
        agent: "agent",
        workspace: "workspace",
        worktree: "worktree",
        base: Some("base"),
    };
    let other = Some("other");
    assert!(open_pin_fits((&1, &1), &own, &own, same));
    assert!(!open_pin_fits((&2, &1), &own, &own, same));
    for changed in [
        OpenTarget { key: other, ..own },
        OpenTarget { key: None, ..own },
        OpenTarget {
            agent: "other",
            ..own
        },
        OpenTarget {
            workspace: "other",
            ..own
        },
        OpenTarget {
            worktree: "other",
            ..own
        },
        OpenTarget { base: other, ..own },
        OpenTarget { base: None, ..own },
    ] {
        assert!(!open_pin_fits((&1, &1), &own, &changed, same));
        assert!(!open_pin_fits((&1, &1), &changed, &own, same));
        assert!(
            changed.key.is_some() && changed.base.is_some()
                || !open_pin_fits((&1, &1), &changed, &changed, same)
        );
    }

    // Each fact of the claim and the receiver counts for the stored request.
    let base = reserving();
    let changes: [(&str, fn(&mut AgentStartupClaim)); 4] = [
        ("another Workspace", |claim| {
            claim.workspace.name = "other".into()
        }),
        ("another Worktree", |claim| {
            claim.worktree.name = "other".into()
        }),
        ("another base", |claim| {
            claim.workspace.resolved_commit = Some("other".into())
        }),
        ("no base", |claim| claim.workspace.resolved_commit = None),
    ];
    let refused = "Agent Open pin does not match the Purge target";
    for (what, change) in changes {
        let mut claim = base.claim.clone();
        change(&mut claim);
        let custody = custody(&claim, &base.context);
        let reservation = custody.reservation().unwrap();
        let bound = custody.bind_open_pin(&base.row, &reservation);
        assert_eq!(corrupt(bound), refused, "{what}");
    }
    let custody = custody(&base.claim, &base.context);
    let reservation = custody.reservation().unwrap();
    let mut foreign: MutationProvenance = custody.purge_plan().unwrap().provenance;
    foreign.originating_fence += 1;
    let mut row = base.row.clone();
    row.insert(
        "startup_open_provenance",
        serialize_to_bson(&foreign).unwrap(),
    );
    assert_eq!(corrupt(custody.bind_open_pin(&row, &reservation)), refused);
    for key in [Bson::Null, Bson::String("other".into())] {
        let mut changed = reservation.clone();
        changed.insert("open_action_key", key);
        assert_eq!(corrupt(custody.bind_open_pin(&base.row, &changed)), refused);
    }
}

#[tokio::test]
async fn a_purge_is_reserved_once_for_its_operation() {
    type Change = fn(&mut Reserving, &mut Rows);
    let parents = vec!["binding", "parents", "fence", "pin"];
    let (written, superseded) = (Confirmed::Applied(()), Confirmed::Superseded);
    // What is changed, the answer, the reads and writes, and the steps.
    let cases: [(&str, Change, Confirmed<()>, usize, Vec<&str>); 6] = [
        ("nothing", |_, _| {}, written, 3, parents.clone()),
        (
            "a write that matches no row",
            |_, rows| rows.matched = 0,
            superseded,
            4,
            parents,
        ),
        (
            "a later fence",
            |start, _| {
                let lease = start.row.get_document_mut("op_lease").unwrap();
                lease.insert("op_fence", 2_i64);
            },
            Confirmed::StaleFence,
            1,
            vec![],
        ),
        (
            "no row",
            |start, _| start.row = doc! {},
            superseded,
            1,
            vec![],
        ),
        (
            "a refused checkout",
            |start, _| {
                start.row.insert(WORKTREE_REFUSAL, Bson::Null);
            },
            superseded,
            2,
            vec![],
        ),
        (
            "another Agent",
            |start, _| start.claim.agent.revision += 1,
            superseded,
            2,
            vec![],
        ),
    ];
    for (what, change, answer, count, effects) in cases {
        let mut start = reserving();
        let mut rows = Rows {
            matched: 1,
            ..Rows::default()
        };
        change(&mut start, &mut rows);
        rows.agent = (!start.row.is_empty()).then(|| start.row.clone());
        let (store, commands) = started(rows).await;
        store.parents.lock().unwrap().push(start.parents());
        let mut session = store.base.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let custody = custody(&start.claim, &start.context);
        let reservation = custody.reservation().unwrap();
        let reserved = custody
            .write_reservation(store.logs(), &claimed_rows(), &mut scope, &reservation)
            .await;
        let reserved = reserved.unwrap();
        let find = ("find", "agents");
        let order = [find, find, ("update", "agents"), find];
        assert_eq!(steps(&commands), expected(&order[..count]), "{what}");
        assert_eq!(store.base.effects(), effects, "{what}");
        let bound = custody.bind_open_pin(&base_row(), &reservation).unwrap();
        let answer = with_value(answer, bound.clone());
        assert_eq!(reserved, answer, "{what}");
        if count > 2 {
            let update = sent(&commands, "update", "updates");
            let set = doc! {"$set": {PURGE: &bound}};
            assert_eq!(update.get_document("u").unwrap(), &set, "{what}");
            let filter = format!("{:?}", update.get_document("q").unwrap());
            for part in [
                doc! {PURGE: {"$exists": false}},
                doc! {PURGE: &bound},
                doc! {"startup_purge_reservation.operation_id": "start-test",
                "startup_purge_reservation.runtime_id": "runtime-abc",
                "startup_purge_reservation.open_receiver": bound.get("open_receiver").unwrap(),
                "startup_purge_reservation.open_action_key": bound.get("open_action_key").unwrap(),
                "startup_purge_reservation.slot": "agt_fixture",
                "startup_purge_reservation.open_payload_sha256": bound.get("open_payload_sha256").unwrap(),
                "startup_purge_reservation.write_fence": {"$lt": 1_i64}},
                doc! {"$exists": true},
            ] {
                assert!(filter.contains(&format!("{part:?}")), "{what}: {part:?}");
            }
        }
    }

    // An operation that is no longer current asks for nothing.
    let start = reserving();
    let (store, commands) = started(Rows::default()).await;
    let mut session = store.base.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let ended = StartupCustody {
        scope_is_current: &|| false,
        ..custody(&start.claim, &start.context)
    };
    let reserved = ended
        .write_reservation(store.logs(), &claimed_rows(), &mut scope, &doc! {})
        .await
        .unwrap();
    assert_eq!(reserved, Confirmed::Superseded);
    assert_eq!(steps(&commands), vec![]);
}

#[tokio::test]
async fn a_purge_is_sent_only_for_its_stored_reservation() {
    let same = |stored: &u8, sent: &u8| stored == sent;
    assert!(reservation_kept(false, Some(&1), &1, same));
    assert!(!reservation_kept(true, Some(&1), &1, same));
    assert!(!reservation_kept(false, Some(&2), &1, same));
    assert!(!reservation_kept(false, None, &1, same));

    type Change = fn(&mut Reserving);
    let read = ["binding", "parents"];
    // What is changed, whether the row is found, the reads and the steps.
    let cases: [(&str, Change, bool, usize, &[&str]); 6] = [
        ("nothing", |_| {}, true, 2, &read),
        ("no row", |start| start.row = doc! {}, false, 1, &[]),
        (
            "another reservation",
            |start| {
                let stored = start.row.get_document_mut(PURGE).unwrap();
                stored.insert("authority_fence", 3_i64);
            },
            false,
            2,
            &[],
        ),
        (
            "no reservation",
            |start| drop(start.row.remove(PURGE)),
            false,
            2,
            &[],
        ),
        (
            "a refused checkout",
            |start| drop(start.row.insert(WORKTREE_REFUSAL, Bson::Null)),
            false,
            2,
            &[],
        ),
        (
            "an Open after the reservation",
            |start| {
                let open = pinned(&start.claim, &start.context);
                start.row.extend(open);
            },
            false,
            2,
            &[],
        ),
    ];
    for (what, change, found, count, effects) in cases {
        let mut start = reserving();
        if what == "an Open after the reservation" {
            for field in pinned(&start.claim, &start.context).keys() {
                start.row.remove(field);
            }
        }
        let own = custody(&start.claim, &start.context);
        let sent = own
            .bind_open_pin(&start.row, &own.reservation().unwrap())
            .unwrap();
        start.row.insert(PURGE, &sent);
        change(&mut start);
        let (store, commands) = started(Rows {
            agent: (!start.row.is_empty()).then(|| start.row.clone()),
            ..Rows::default()
        })
        .await;
        store.parents.lock().unwrap().push(start.parents());
        let mut session = store.base.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let custody = custody(&start.claim, &start.context);
        let seen = custody
            .read_reservation(store.logs(), &claimed_rows(), &mut scope, &sent)
            .await;
        match seen.unwrap() {
            Some(Confirmed::Replayed(plan)) => {
                assert!(found, "{what}");
                // The plan keeps the request that the stored reservation was bound to.
                let bound = sent.get_str("open_payload_sha256").ok();
                assert!(bound.is_some_and(|digest| digest.len() == 64));
                assert_eq!(plan.authority_fence, 2);
                assert_eq!(plan.open_payload_sha256.as_deref(), bound);
            }
            // Without a row its fence is already gone.
            Some(Confirmed::Superseded) => assert_eq!(what, "no row"),
            None => assert!(!found, "{what}"),
            Some(_) => panic!("{what}"),
        }
        let find = ("find", "agents");
        assert_eq!(steps(&commands), expected(&[find, find][..count]), "{what}");
        assert_eq!(store.base.effects(), effects, "{what}");
    }

    // Changed parents are read, but never pinned or fenced.
    let mut start = reserving();
    let own = custody(&start.claim, &start.context);
    let sent = own
        .bind_open_pin(&start.row, &own.reservation().unwrap())
        .unwrap();
    start.row.insert(PURGE, &sent);
    let (store, _) = started(Rows {
        agent: Some(start.row.clone()),
        ..Rows::default()
    })
    .await;
    let mut session = store.base.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let custody = custody(&start.claim, &start.context);
    let seen = custody
        .read_reservation(store.logs(), &claimed_rows(), &mut scope, &sent)
        .await;
    assert!(seen.unwrap().is_none());
    assert_eq!(store.base.effects(), read);
}

fn base_row() -> Document {
    reserving().row
}

/// Hold this startup until the given time.
async fn hold(
    start: &Reserving,
    row: Document,
    until: i64,
) -> (
    Result<Confirmed<Document>, ApplyError>,
    StartedStore,
    super::scripted_server::Commands,
) {
    let (mut store, commands) = started(Rows {
        agent: Some(row),
        matched: 1,
        ..Rows::default()
    })
    .await;
    store.entries = vec![start.created.clone()];
    store.parents.lock().unwrap().push(start.parents());
    let mut session = store.base.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let mut context = start.context.clone();
    context.lease.phase = OpExecPhase::Executing;
    let held = custody(&start.claim, &context)
        .write_hold(store.logs(), &hold_steps(), &mut scope, until)
        .await;
    (held, store, commands)
}

#[tokio::test]
async fn a_wait_never_goes_past_its_limit() {
    for (requested, limit, end) in [(3, 5, 3), (5, 5, 5), (7, 5, 5), (i64::MIN, 0, i64::MIN)] {
        assert_eq!(wait_until(requested, limit), end);
    }
    // The next attempt waits for the policy, but not past the deadline of its operation, and the
    // lease ends with the wait.
    let start = reserving();
    let (deadline, lease) = (
        start.context.lease.deadline_at_ms,
        start.context.lease.lease_until_ms,
    );
    assert!(lease < deadline);
    for (until, due, lease_end) in [
        (lease - 1, lease - 1, lease - 1),
        (lease + 1, lease + 1, lease),
        (deadline + 1, deadline, lease),
    ] {
        let (held, _, commands) = hold(&start, start.row.clone(), until).await;
        let Confirmed::Applied(filter) = held.unwrap() else {
            panic!("no hold")
        };
        let time = mongodb::bson::DateTime::from_millis(due);
        let time = time.try_to_rfc3339_string().unwrap();
        assert_eq!(filter.get_str("work_ready_at").unwrap(), time);
        assert_eq!(filter.get_str("record.work.ready_at").unwrap(), time);
        let marker = filter.get_document(STARTUP_HOLD).unwrap();
        assert_eq!(marker.get_i64("retry_not_before_ms").unwrap(), until);
        let update = sent(&commands, "update", "updates");
        let fields = update.get_document("u").unwrap();
        let fields = fields.get_document("$set").unwrap();
        assert_eq!(
            fields.get_i64("op_lease.lease_until_ms").unwrap(),
            lease_end
        );
        assert_eq!(fields.get_str("work_ready_at").unwrap(), time);
    }
}

#[tokio::test]
async fn a_startup_shows_one_hold() {
    let stored = StoredHold {
        operation: Some("own"),
        origin: Some(2),
        position: 4,
    };
    let step = |stored, last| hold_step(stored, "own", 2, last);
    assert_eq!(step(None, 4), HoldStep::Append(5));
    assert_eq!(step(None, u64::MAX), HoldStep::LogFull);
    assert_eq!(step(Some(stored), 4), HoldStep::Keep(4));
    assert_eq!(step(Some(stored), 9), HoldStep::Keep(4));
    let other = Some("other");
    for (hold, last) in [
        (stored, 3),
        (
            StoredHold {
                position: 0,
                ..stored
            },
            4,
        ),
        (
            StoredHold {
                position: -1,
                ..stored
            },
            4,
        ),
        (
            StoredHold {
                operation: other,
                ..stored
            },
            4,
        ),
        (
            StoredHold {
                operation: None,
                ..stored
            },
            4,
        ),
        (
            StoredHold {
                origin: Some(3),
                ..stored
            },
            4,
        ),
        (
            StoredHold {
                origin: None,
                ..stored
            },
            4,
        ),
    ] {
        assert_eq!(step(Some(hold), last), HoldStep::OtherOperation);
    }

    // The first hold writes its row with the Agent.
    let start = reserving();
    let until = start.context.lease.lease_until_ms;
    let (held, store, commands) = hold(&start, start.row.clone(), until).await;
    let Confirmed::Applied(filter) = held.unwrap() else {
        panic!("no hold")
    };
    let find = ("find", "agents");
    let write = [find, find, ("update", "agents"), ("insert", "agent_log")];
    assert_eq!(steps(&commands), expected(&write));
    let effects = ["binding", "parents", "fence", "pin", "scan"];
    assert_eq!(store.base.effects(), effects);
    let revision = start.claim.agent.revision as i64 + 1;
    let marker = |attempts: i64, revision: i64| {
        doc! {
            "operation_id": "start-test", "originating_fence": 1_i64, "marker_seq": 2_i64,
            "retry_not_before_ms": until, "attempts": attempts, "revision": revision,
        }
    };
    let first = marker(1, revision);
    assert_eq!(filter.get_document(STARTUP_HOLD).unwrap(), &first);
    assert_eq!(filter.get_i64("revision").unwrap(), revision);
    assert_eq!(filter.get_i64("record.work.attempts").unwrap(), 1);
    assert_eq!(filter.get_i64("op_lease.op_fence").unwrap(), 1);
    let written = sent(&commands, "insert", "documents");
    assert_eq!(written.get_i64("seq").unwrap(), 2);
    let update = sent(&commands, "update", "updates");
    let fields = update.get_document("u").unwrap();
    let fields = fields.get_document("$set").unwrap();
    assert_eq!(fields.get_document(STARTUP_HOLD).unwrap(), &first);
    assert_eq!(fields.get_i64("last_seq").unwrap(), 2);

    // Another attempt keeps that row and only moves the Agent on.
    let mut later = reserving();
    later.claim.agent.conversation.last_seq = 2;
    later.row = agent_document(&later.claim.agent).unwrap();
    let lease = serialize_to_bson(&later.context.lease).unwrap();
    later.row.insert("op_lease", lease);
    later.row.insert(STARTUP_HOLD, &first);
    let (held, store, commands) = hold(&later, later.row.clone(), until).await;
    let Confirmed::Applied(filter) = held.unwrap() else {
        panic!("no hold")
    };
    assert_eq!(steps(&commands), expected(&write[..3]));
    assert_eq!(store.base.effects(), &effects[..4]);
    assert_eq!(filter.get_document(STARTUP_HOLD).unwrap(), &first);

    // The marker of another operation, a damaged one, and an Agent that is no longer claimed.
    let mut foreign = first.clone();
    foreign.insert("operation_id", "other");
    let refused = "Startup hold belongs to a different operation";
    for (stored, text) in [
        (Bson::Document(foreign), Some(refused)),
        (Bson::Null, Some("Invalid startup hold")),
        (Bson::Document(doc! {"operation_id": "start-test"}), None),
    ] {
        let mut row = later.row.clone();
        row.insert(STARTUP_HOLD, stored);
        let (held, _, commands) = hold(&later, row, until).await;
        let seen = corrupt(held);
        assert!(text.is_none_or(|text| text == seen), "{seen}");
        assert_eq!(steps(&commands), expected(&[find, find]));
    }
    later.claim.agent.revision += 1;
    let (held, _, commands) = hold(&later, later.row.clone(), until).await;
    assert!(matches!(held, Ok(Confirmed::Superseded)));
    assert_eq!(steps(&commands), expected(&[find, find]));
}
