//! A starting Agent keeps its lease only for its claim, below its parents and with its receiver.
use super::{
    admission_records::Rows,
    agent_startup_projection::{starting, AgentRows},
    mongo_peer::{found, Peer},
    startup_parents::{live, read_sandbox, rows},
};
use cma_core_store::{
    agent_log_segments::{
        read_observation::ReadPort,
        startup_failure::{
            lineage::startup_write_filter, notice::evidence::matches_startup_record,
        },
    },
    agent_worker_transaction::startup_custody::{rules::*, *},
    guarded::GuardedWriteError,
    sandbox_storage::agent_records::agent_document,
};
use layer2_core::{
    agent_ownership::{Authority, OwnershipToken, PROTOCOL_VERSION},
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        store::{AgentStartupClaim, SandboxStoreError},
        Agent,
    },
    AgentId,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, DateTime, Document};
use std::{sync::Mutex, time::Duration};
use tokio::time::Instant;

fn same_record(
    row: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    matches_startup_record(row, current, claim, |_, _| Ok::<_, ()>(()))
}

/// The application without owned Agents.
const READS: StartupReads<()> = StartupReads {
    read_agent: <AgentRows as ReadPort>::read_agent,
    read_sandbox,
    same_record,
    fence_owner: None,
};

/// A running startup of an application without owned Agents.
fn startup() -> AgentStartupClaim {
    let mut claim = live(starting().0);
    claim.receiver_epoch = None;
    claim
}

/// The stored row of this startup, one millisecond before its lease ends.
fn stored(claim: &AgentStartupClaim) -> Document {
    let mut row = agent_document(&claim.agent).unwrap();
    row.insert("op_lease", serialize_to_bson(&claim.lease).unwrap());
    let epoch = claim.receiver_epoch.map(|epoch| epoch as i64);
    row.insert("startup_receiver_epoch", epoch);
    let now = DateTime::from_millis(claim.lease.lease_until_ms - 1);
    row.insert("custody_time", now);
    row
}

/// A server with this Agent row and these parents, on which only the first writes match.
async fn server(agent: Document, parents: Rows, matching: usize) -> Peer {
    let left = Mutex::new(matching);
    Peer::start(move |command| {
        if command.contains_key("update") {
            let mut left = left.lock().unwrap();
            let matched = i32::from(*left > 0);
            *left = left.saturating_sub(1);
            return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
        }
        let named = command.get_str("find").or(command.get_str("aggregate"));
        match named.ok()? {
            "agents" => found(command, vec![agent.clone()]),
            _ => parents.answer(command),
        }
    })
    .await
}

type Held = Result<Option<ActiveOpLease>, GuardedWriteError>;

async fn hold(
    peer: &Peer,
    claim: &AgentStartupClaim,
    renew: Option<&ActiveOpLease>,
) -> (Held, Vec<Document>) {
    let mut session = peer.client.start_session().await.unwrap();
    let clock = CustodyClock::UntilDeadline;
    let held = peer
        .store()
        .hold_startup((&(), &READS), claim, renew, clock, &mut session)
        .await;
    let held = held.map(|(lease, commits)| {
        assert_eq!(commits, lease.is_some() && renew.is_some());
        lease
    });
    let sent = peer.sent();
    let session = sent[0].get_document("lsid").unwrap();
    assert!(sent
        .iter()
        .all(|command| command.get_document("lsid").unwrap() == session));
    (held, sent)
}

/// The operation and the collection of each command.
fn named(sent: &[Document]) -> Vec<(&str, &str)> {
    sent.iter()
        .map(|command| {
            let (operation, collection) = command.iter().next().unwrap();
            (operation.as_str(), collection.as_str().unwrap())
        })
        .collect()
}

const READ: [(&str, &str); 5] = [
    ("find", "agents"),
    ("aggregate", "agents"),
    ("find", "sandboxes"),
    ("find", "workspaces"),
    ("find", "worktrees"),
];
const WRITTEN: [(&str, &str); 5] = [
    ("update", "sandboxes"),
    ("update", "workspaces"),
    ("update", "worktrees"),
    ("update", "agents"),
    ("update", "agents"),
];

fn lease_of(held: Held) -> Option<ActiveOpLease> {
    match held {
        Ok(lease) => lease,
        Err(GuardedWriteError::Invalid(text)) => panic!("{text}"),
        Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
    }
}

fn refusal(held: Held) -> String {
    match held {
        Err(GuardedWriteError::Invalid(text)) => text,
        Err(GuardedWriteError::Mongo(error)) => panic!("{error}"),
        Ok(_) => panic!("accepted"),
    }
}

#[test]
fn a_running_start_is_held_until_its_deadline() {
    use MajorOpKind as K;
    let (running, ending) = (OpExecPhase::Executing, OpExecPhase::FencingRollback);
    let start = |phase, recovery| custody_clock(K::StartAgent, phase, recovery);
    assert_eq!(start(running, false), Some(CustodyClock::UntilDeadline));
    assert_eq!(start(ending, false), None);
    assert_eq!(start(running, true), Some(CustodyClock::LeaseOnly));
    assert_eq!(start(ending, true), Some(CustodyClock::LeaseOnly));
    for kind in [
        K::ClaimPreparedSandbox,
        K::ProvisionSandbox,
        K::CreateWorkspace,
        K::RemoveWorkspace,
        K::Turn,
        K::StopAgent,
        K::RestartAgent,
        K::DeleteAgent,
        K::PauseSandbox,
        K::ReviveSandbox,
        K::UpdateSandboxImage,
        K::RetireSandbox,
    ] {
        for (phase, recovery) in [
            (running, false),
            (running, true),
            (ending, false),
            (ending, true),
        ] {
            assert_eq!(custody_clock(kind, phase, recovery), None, "{kind:?}");
        }
    }
}

#[tokio::test]
async fn a_startup_is_read_by_the_clock_of_its_claim() {
    let claim = startup();
    let now = doc! {"$toLong": "$$NOW"};
    let lease = doc! {"$gt": ["$op_lease.lease_until_ms", now.clone()]};
    let deadline = doc! {"$gt": ["$op_lease.deadline_at_ms", now]};
    for (clock, live) in [
        (
            CustodyClock::UntilDeadline,
            vec![lease.clone(), deadline.clone()],
        ),
        (CustodyClock::LeaseOnly, vec![lease.clone()]),
    ] {
        let peer = server(stored(&claim), rows(&claim), 0).await;
        let mut session = peer.client.start_session().await.unwrap();
        let held = peer
            .store()
            .read_or_renew_startup((&(), &READS), &claim, None, clock, &mut session)
            .await;
        assert_eq!(lease_of(held), Some(claim.lease.clone()));
        let sent = peer.sent();
        assert_eq!(named(&sent), READ);
        let read = sent[1].get_array("pipeline").unwrap();
        let expected = doc! {
            "_id": "agt_fixture", "status": "starting", "owner": "owner",
            "sandbox_id": claim.sandbox.id.as_str(), "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(), "op_lease.op_id": &claim.lease.op_id,
            "op_lease.owner_member": &claim.lease.owner_member, "startup_receiver_epoch": Bson::Null,
            "$expr": {"$and": live},
        };
        assert_eq!(read[0], doc! {"$match": expected}.into());
        assert_eq!(read[1], doc! {"$set": {"custody_time": "$$NOW"}}.into());
    }
}

#[tokio::test]
async fn a_receiver_is_the_claimed_one_only_in_the_same_form() {
    let forms = [
        (None, StoredEpoch::Absent),
        (Some(Bson::Null), StoredEpoch::Null),
        (Some(Bson::Int64(4)), StoredEpoch::Number(4)),
        (Some(Bson::Int64(5)), StoredEpoch::Number(5)),
        (Some(Bson::Int32(4)), StoredEpoch::Other),
        (Some(Bson::String("4".into())), StoredEpoch::Other),
    ];
    for (value, form) in &forms {
        assert_eq!(stored_epoch(value.as_ref()), *form);
        for (_, claimed) in &forms {
            let known = !matches!(form, StoredEpoch::Absent | StoredEpoch::Other);
            assert_eq!(same_receiver(*form, *claimed), known && form == claimed);
        }
    }
    for (kind, value) in super::bson_values::every_value() {
        let form = match kind {
            "Null" => StoredEpoch::Null,
            "Int64" => StoredEpoch::Number(3),
            _ => StoredEpoch::Other,
        };
        assert_eq!(stored_epoch(Some(&value)), form, "{kind}");
    }
    // A row of the server with another receiver ends the read before its parents.
    let claim = startup();
    for epoch in [None, Some(Bson::Int64(4))] {
        let mut row = stored(&claim);
        row.remove("startup_receiver_epoch");
        row.extend(epoch.map(|epoch| ("startup_receiver_epoch".to_owned(), epoch)));
        let peer = server(row, rows(&claim), 5).await;
        let (held, sent) = hold(&peer, &claim, None).await;
        assert_eq!(lease_of(held), None);
        assert_eq!(named(&sent), READ[..2]);
    }
}

#[tokio::test]
async fn a_changed_startup_ends_the_claim() {
    let claim = startup();
    let changes: [(fn(&mut AgentStartupClaim), usize); 4] = [
        // The fence of the row is newer than the claimed one.
        (|stored| stored.lease.op_fence += 1, 1),
        (
            |stored| stored.agent.updated_at = "2027-01-01T00:00:00Z".into(),
            2,
        ),
        (|stored| stored.lease.op_id = "other".into(), 2),
        (|stored| stored.lease.owner_member = "other".into(), 2),
    ];
    for (change, reads) in changes {
        let mut changed = claim.clone();
        change(&mut changed);
        let peer = server(stored(&changed), rows(&claim), 5).await;
        let (held, sent) = hold(&peer, &claim, Some(&claim.lease)).await;
        assert_eq!(lease_of(held), None);
        assert_eq!(named(&sent), READ[..reads]);
    }
}

#[tokio::test]
async fn a_changed_parent_ends_the_claim() {
    let same = |held: &u8, claimed: &u8| held == claimed;
    assert!(claimed_parents(true, &1, &1, same));
    assert!(!claimed_parents(true, &2, &1, same));
    assert!(!claimed_parents(false, &1, &1, |_, _| panic!(
        "the Worktree is not compared"
    )));

    let claim = startup();
    let changes: [fn(&mut AgentStartupClaim); 4] = [
        |stored| stored.worktree.revision += 1,
        |stored| stored.worktree.base_commit = "f".repeat(40),
        |stored| stored.workspace.resolved_commit = Some("f".repeat(40)),
        |stored| stored.workspace.owner.0 = "other".into(),
    ];
    for change in changes {
        let mut changed = claim.clone();
        change(&mut changed);
        let peer = server(stored(&claim), rows(&changed), 5).await;
        let (held, sent) = hold(&peer, &claim, Some(&claim.lease)).await;
        assert_eq!(lease_of(held), None);
        assert_eq!(named(&sent), READ);
    }
}

#[tokio::test]
async fn only_the_incumbent_renews_a_startup() {
    let same = |stored: &u8, incumbent: &u8| stored == incumbent;
    assert_eq!(custody_step(&1, None, same), CustodyStep::Keep);
    assert_eq!(custody_step(&1, Some(&1), same), CustodyStep::Renew);
    assert_eq!(custody_step(&1, Some(&2), same), CustodyStep::Refuse);

    let claim = startup();
    let row = stored(&claim);
    let mut earlier = claim.lease.clone();
    earlier.lease_until_ms -= 1;
    let peer = server(row.clone(), rows(&claim), 5).await;
    let (held, sent) = hold(&peer, &claim, Some(&earlier)).await;
    assert_eq!(lease_of(held), None);
    assert_eq!(named(&sent), READ);

    // The first write that does not match ends the renewal. The last one asks why.
    let renewed = claim.lease.renew(claim.lease.lease_until_ms - 1).unwrap();
    for matching in 0..=5 {
        let peer = server(row.clone(), rows(&claim), matching).await;
        let (held, sent) = hold(&peer, &claim, Some(&claim.lease)).await;
        assert_eq!(lease_of(held), (matching == 5).then(|| renewed.clone()));
        let written: Vec<_> = named(&sent)
            .into_iter()
            .filter(|(operation, _)| *operation == "update")
            .collect();
        assert_eq!(written, WRITTEN[..5.min(matching + 1)]);
        if matching == 5 {
            let write = |index: usize| {
                let write = &sent[5 + index].get_array("updates").unwrap()[0];
                write.as_document().unwrap().clone()
            };
            let pin = write(3);
            let filter = startup_write_filter(&row, &claim).ok().unwrap();
            assert_eq!(pin.get_document("q").unwrap(), &filter);
            let revision = doc! {"$inc": {"agent_startup_claim_revision": 1_i64}};
            assert_eq!(pin.get_document("u").unwrap(), &revision);
            let lease = write(4);
            let renewal = doc! {"$set": {"op_lease.lease_until_ms": renewed.lease_until_ms}};
            assert_eq!(lease.get_document("u").unwrap(), &renewal);
        }
    }
}

#[test]
fn only_a_renewed_lease_is_committed() {
    assert!(renewal_committed(true, true));
    for (held, renews) in [(true, false), (false, true), (false, false)] {
        assert!(!renewal_committed(held, renews));
    }
}

#[tokio::test]
async fn an_unserved_receiver_holds_nothing() {
    let mut claim = startup();
    claim.receiver_epoch = Some(4);
    let reads = StartupReads::<()> {
        fence_owner: Some(|_, _, _| panic!("no receiver is served")),
        ..READS
    };
    let peer = server(stored(&claim), rows(&claim), 5).await;
    let mut session = peer.client.start_session().await.unwrap();
    let clock = CustodyClock::UntilDeadline;
    let renew = Some(&claim.lease);
    let held = peer
        .store()
        .read_or_renew_startup((&(), &reads), &claim, renew, clock, &mut session)
        .await;
    assert_eq!(lease_of(held), None);
    assert_eq!(named(&peer.sent()), READ);
}

#[tokio::test]
async fn a_damaged_startup_keeps_the_text_of_its_reader() {
    let claim = startup();
    let damaged = |change: fn(&mut Document)| {
        let mut row = stored(&claim);
        change(&mut row);
        row
    };
    let unread = damaged(|row| drop(row.remove("record")));
    let text = <AgentRows as ReadPort>::read_agent(&unread).unwrap_err();
    let untimed = damaged(|row| drop(row.remove("custody_time")));
    let missing = untimed.get_datetime("custody_time").unwrap_err();
    for (row, text, commands) in [
        (unread, text.to_string(), 2),
        // The time is read after the parents are pinned.
        (untimed, missing.to_string(), 8),
    ] {
        let peer = server(row, rows(&claim), 5).await;
        let (held, sent) = hold(&peer, &claim, Some(&claim.lease)).await;
        assert_eq!(refusal(held), text);
        assert_eq!(sent.len(), commands);
    }
}

#[tokio::test]
async fn an_unknown_lease_is_kept_only_with_its_receiver() {
    let unasked = || -> bool { panic!("the receiver is not asked for") };
    assert!(lease_confirmed(true, false, unasked));
    assert!(!lease_confirmed(false, false, unasked));
    assert!(!lease_confirmed(false, true, unasked));
    assert!(lease_confirmed(true, true, || true));
    assert!(!lease_confirmed(true, true, || false));

    let claim = startup();
    let renewed = claim.lease.renew(claim.lease.lease_until_ms - 1).unwrap();
    let postimage = starting_postimage(&claim, &renewed).unwrap();
    let expected = doc! {
        "_id": "agt_fixture",
        "$expr": {"$and": [
            {"$eq": ["$_id", {"$literal": "agt_fixture"}]},
            {"$eq": ["$status", {"$literal": "starting"}]},
            {"$eq": ["$owner", {"$literal": "owner"}]},
            {"$eq": ["$sandbox_id", {"$literal": claim.sandbox.id.as_str()}]},
            {"$eq": ["$workspace_id", {"$literal": claim.workspace.id.as_str()}]},
            {"$eq": ["$worktree_id", {"$literal": claim.worktree.id.as_str()}]},
            {"$eq": ["$op_lease", {"$literal": serialize_to_bson(&renewed).unwrap()}]},
            {"$eq": [{"$type": "$startup_receiver_epoch"}, {"$type": {"$literal": Bson::Null}}]},
            {"$eq": ["$startup_receiver_epoch", {"$literal": Bson::Null}]},
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        ]},
    };
    assert_eq!(postimage, expected);
    let token = OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        epoch: 4,
        protocol: PROTOCOL_VERSION,
    };
    let authority = Authority::new(token, Instant::now() + Duration::from_secs(60));
    for (is_stored, owned, unserved, served) in [
        (true, false, true, true),
        (true, true, false, true),
        (false, false, false, false),
        (false, true, false, false),
    ] {
        let row = is_stored.then(|| stored(&claim));
        let peer = Peer::start(move |command| found(command, row.iter().cloned().collect())).await;
        let store = peer.store();
        let confirm = || store.confirm_starting_lease(postimage.clone(), owned);
        assert_eq!(confirm().await, Ok(unserved));
        assert_eq!(authority.run(confirm()).await.unwrap(), Ok(served));
        for command in peer.sent() {
            assert_eq!(command.get_document("filter").unwrap(), &expected);
            let concern = command.get_document("readConcern").unwrap();
            assert_eq!(concern.get_str("level").unwrap(), "majority");
        }
    }
    let failing = |_: &Document| Some(doc! {"ok": 0, "code": 13_i32, "errmsg": "fixture failure"});
    let peer = Peer::start(failing).await;
    let confirmed = peer.store().confirm_starting_lease(postimage, false).await;
    match confirmed {
        Err(SandboxStoreError::Unavailable(text)) => assert!(text.contains("fixture failure")),
        other => panic!("unexpected answer {other:?}"),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn unknown_startup_confirmation_requires_whole_typed_fields() {
    async fn confirmed(store: &cma_core_store::CoreStore, claim: &AgentStartupClaim) -> [bool; 2] {
        let postimage = starting_postimage(claim, &claim.lease).unwrap();
        let lookup = store
            .confirm_starting_lease(postimage, false)
            .await
            .unwrap();
        let readback = store
            .confirm_startup_commit(claim, &claim.lease, false, SandboxStoreError::Unavailable)
            .await
            .unwrap();
        [lookup, readback]
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "startup_custody_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let rows = db.collection::<Document>("agents");
    let store = cma_core_store::CoreStore::new(db.clone());
    let mut claim = startup();
    claim.lease.lease_until_ms = i64::MAX;
    let id = doc! {"_id": claim.agent.id.as_str()};

    for (epoch, observed) in [(None, Bson::Null), (Some(4), Bson::Int64(4))] {
        claim.receiver_epoch = epoch;
        let row = stored(&claim);
        rows.replace_one(id.clone(), row.clone())
            .upsert(true)
            .await
            .unwrap();
        assert_eq!(row.get("startup_receiver_epoch"), Some(&observed));
        assert_eq!(confirmed(&store, &claim).await, [true, true]);

        for field in [
            "status",
            "owner",
            "sandbox_id",
            "workspace_id",
            "worktree_id",
            "op_lease",
            "startup_receiver_epoch",
        ] {
            let mut wrapped = row.clone();
            wrapped.insert(field, Bson::Array(vec![row.get(field).unwrap().clone()]));
            rows.replace_one(id.clone(), wrapped).await.unwrap();
            assert_eq!(confirmed(&store, &claim).await, [false, false], "{field}");
        }
        let mut absent = row.clone();
        absent.remove("startup_receiver_epoch");
        rows.replace_one(id.clone(), absent).await.unwrap();
        assert_eq!(confirmed(&store, &claim).await, [false, false]);

        for wrong_epoch in [Bson::Int32(4), Bson::Int64(5)] {
            let mut wrong = row.clone();
            wrong.insert("startup_receiver_epoch", wrong_epoch);
            rows.replace_one(id.clone(), wrong).await.unwrap();
            assert_eq!(confirmed(&store, &claim).await, [false, false]);
        }
    }

    claim.lease.lease_until_ms = 0;
    rows.replace_one(id, stored(&claim)).await.unwrap();
    assert_eq!(confirmed(&store, &claim).await, [false, false]);
    db.drop().await.unwrap();
}

#[test]
fn a_startup_keeps_its_operation_and_its_receiver() {
    let (four, five) = (StoredEpoch::Number(4), StoredEpoch::Number(5));
    assert!(startup_claimed(true, four, four));
    assert!(startup_claimed(true, StoredEpoch::Null, StoredEpoch::Null));
    assert!(!startup_claimed(false, four, four));
    assert!(!startup_claimed(true, five, four));
}

#[tokio::test]
async fn commit_readback_checks_every_observed_field() {
    let mut claim = startup();
    claim.receiver_epoch = Some(4);
    let expected = starting_postimage(&claim, &claim.lease).unwrap();
    let original = stored(&claim);
    let until = claim.lease.lease_until_ms;
    let changes = [
        None,
        Some(("_id", Bson::String("foreign".into()))),
        Some(("owner", Bson::String("foreign".into()))),
        Some(("sandbox_id", Bson::String("foreign".into()))),
        Some(("workspace_id", Bson::String("foreign".into()))),
        Some(("worktree_id", Bson::String("foreign".into()))),
        Some(("status", Bson::String("ready".into()))),
        Some(("op_lease", Bson::Document(doc! {"lease_until_ms": until}))),
        Some(("startup_receiver_epoch", Bson::Int64(5))),
        Some(("startup_receiver_epoch", Bson::Int32(4))),
        Some(("startup_receiver_epoch", Bson::Null)),
        Some(("custody_time", Bson::DateTime(DateTime::from_millis(until)))),
        Some(("custody_time", Bson::Null)),
    ];
    for change in changes {
        let mut row = original.clone();
        if let Some((field, value)) = &change {
            row.insert(*field, value.clone());
        }
        let peer = Peer::start(move |command| found(command, vec![row.clone()])).await;
        let confirmed = peer
            .store()
            .confirm_startup_commit(&claim, &claim.lease, false, SandboxStoreError::Unavailable)
            .await;
        assert_eq!(confirmed, Ok(change.is_none()), "{change:?}");
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        let command = &sent[0];
        assert_eq!(command.get_str("aggregate").unwrap(), "agents");
        let plan = command.get_array("pipeline").unwrap();
        assert_eq!(
            plan[0]
                .as_document()
                .unwrap()
                .get_document("$match")
                .unwrap(),
            &expected
        );
        assert_eq!(
            command
                .get_document("readConcern")
                .unwrap()
                .get_str("level")
                .unwrap(),
            "majority"
        );
    }

    claim.receiver_epoch = Some(u64::MAX);
    let peer = Peer::start(|_| panic!("an unencodable epoch must be refused before reading")).await;
    let answered = peer
        .store()
        .confirm_startup_commit(&claim, &claim.lease, false, SandboxStoreError::Unavailable)
        .await;
    assert!(matches!(answered, Err(SandboxStoreError::Unavailable(_))));
    assert!(peer.sent().is_empty());
}
