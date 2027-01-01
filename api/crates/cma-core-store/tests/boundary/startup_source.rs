//! A started Agent is published only from the claimed row, below its claimed parents.
use super::{
    agent_startup_projection::{AgentRows, StartedStore},
    command_row_authority::command,
    mongo_peer::{found, Peer},
    startup_parents::{read_sandbox, rows},
    startup_readback::{published, EVIDENCE, READBACK},
    startup_ready::{claim, proof, sent_row},
};
use cma_core_store::{
    agent_log_segments::read_observation::ReadPort,
    agent_worker_transaction::{
        startup_custody::StartupReads,
        startup_source::{rules::*, *},
    },
    guarded::GuardedWriteError,
};
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{AgentStartupClaim, AgentStartupPublication as Answer, SandboxStoreError},
    Agent, AgentStopReason, WorktreeStatus,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

/// The stored Agent is the claimed one, except for a title.
fn same_record(
    _: &Document,
    current: &Agent,
    claim: &AgentStartupClaim,
) -> Result<bool, SandboxStoreError> {
    Ok(current.title == claim.agent.title)
}

fn titled<'a>(
    _: &'a StartedStore,
    (_, current): (&'a Document, &'a Agent),
    _: &'a AgentStartupClaim,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, GuardedWriteError>> {
    let owned = current.title.as_deref() == Some("Owner");
    Box::pin(async move { Ok(owned) })
}

const STEPS: SourceSteps<StartedStore> = SourceSteps {
    reads: StartupReads {
        read_agent: <AgentRows as ReadPort>::read_agent,
        read_sandbox,
        same_record,
        fence_owner: None,
    },
    readback: READBACK,
    titled,
};

/// A server with this Agent row and the parents of this claim.
struct Server {
    row: Option<Document>,
    parents: Vec<(&'static str, Document)>,
    /// Whether the time of the lease has passed on the server.
    expired: bool,
    observation: Option<Document>,
    /// The collection whose write matches nothing.
    misses: Option<&'static str>,
}

fn server(claim: &AgentStartupClaim) -> Server {
    Server {
        row: Some(sent_row(claim)),
        parents: rows(claim).0,
        expired: false,
        observation: None,
        misses: None,
    }
}

/// The names of the commands, each with its collection.
fn steps(sent: &[Document]) -> Vec<String> {
    let name = |sent: &Document| {
        let (command, rows) = sent.iter().next().unwrap();
        format!("{command} {}", rows.as_str().unwrap_or_default())
    };
    sent.iter().map(name).collect()
}

fn observed(mut row: Document) -> Document {
    let lease = row.get_document("op_lease").unwrap();
    let until = lease.get_i64("lease_until_ms").unwrap();
    let deadline = lease.get_i64("deadline_at_ms").unwrap();
    let now = until.min(deadline) - 1;
    row.insert(
        "startup_observed_at",
        mongodb::bson::DateTime::from_millis(now),
    );
    row
}

async fn source(
    server: Server,
    claim: &AgentStartupClaim,
) -> (Result<StartupSource, GuardedWriteError>, Vec<Document>) {
    let peer = Peer::start(move |command| {
        if let Ok(rows) = command.get_str("update") {
            let matched = i32::from(server.misses != Some(rows));
            return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
        }
        if command.get_str("aggregate").ok() == Some("agents") {
            let rows = if server.expired {
                vec![]
            } else if let Some(observation) = &server.observation {
                vec![observation.clone()]
            } else {
                server.row.iter().cloned().map(observed).collect()
            };
            return found(command, rows);
        }
        let name = command.get_str("find").ok()?;
        let filter = command.get_document("filter").unwrap();
        let id = filter.get("_id");
        let agent = server.row.iter().map(|row| ("agents", row));
        let parents = server.parents.iter().map(|(name, row)| (*name, row));
        let rows = agent
            .chain(parents)
            .filter(|(rows, row)| *rows == name && row.get("_id") == id);
        found(command, rows.map(|(_, row)| row.clone()).collect())
    })
    .await;
    let store = StartedStore::on(peer.client.clone());
    let mut session = peer.client.start_session().await.unwrap();
    let core = peer.store();
    let answer = core
        .verify_startup_source((store.logs(), &STEPS), claim, &proof(claim), &mut session)
        .await;
    (answer, peer.sent())
}

fn refused(answer: Result<StartupSource, GuardedWriteError>) -> Answer {
    match answer.unwrap() {
        StartupSource::Refused(answer) => answer,
        StartupSource::Fresh(_) => panic!("a refused start is published"),
    }
}

#[tokio::test]
async fn a_start_is_published_from_its_claimed_row() {
    let claim = claim();
    let (answer, sent) = source(server(&claim), &claim).await;
    let StartupSource::Fresh(snapshot) = answer.unwrap() else {
        panic!("the claimed start is refused");
    };
    assert_eq!(snapshot.current.id, claim.agent.id);
    assert_eq!(snapshot.hierarchy.worktree, claim.worktree);
    assert_eq!(snapshot.row, sent_row(&claim));
    let order = [
        "find agents",
        "find agents",
        "aggregate agents",
        "find sandboxes",
        "find workspaces",
        "find worktrees",
        "update sandboxes",
        "update workspaces",
        "update worktrees",
    ];
    assert_eq!(steps(&sent), order);

    // A receipt answers without any other question to the row.
    let mut done = server(&claim);
    let (_, row, stored) = published(&claim);
    (done.row, done.parents) = (Some(row), stored);
    assert_eq!(refused(source(done, &claim).await.0), Answer::Replayed);
    let mut gone = server(&claim);
    gone.row = None;
    assert_eq!(refused(source(gone, &claim).await.0), Answer::Superseded);
    let mut later = server(&claim);
    let row = later.row.as_mut().unwrap();
    let lease = row.get_document_mut("op_lease").unwrap();
    lease.insert("op_fence", 2_i64);
    assert_eq!(refused(source(later, &claim).await.0), Answer::StaleFence);
}

#[tokio::test]
async fn a_stop_request_ends_a_start() {
    for bits in 0..4_u8 {
        let [stop_asked, live] = [1, 2].map(|bit| bits & bit != 0);
        assert_eq!(start_continues(stop_asked, live), bits == 2);
    }
    let claim = claim();
    let mut stopped = claim.clone();
    stopped.agent.requested_stop_reason = Some(AgentStopReason::Owner);
    let (answer, sent) = source(server(&stopped), &claim).await;
    assert_eq!(refused(answer), Answer::Superseded);
    assert_eq!(steps(&sent), ["find agents", "find agents"]);
}

#[tokio::test]
async fn a_start_ends_by_the_clock_of_the_server() {
    let claim = claim();
    let mut expired = server(&claim);
    expired.expired = true;
    let (answer, sent) = source(expired, &claim).await;
    assert_eq!(refused(answer), Answer::Superseded);
    let revision = i64::try_from(claim.agent.revision).unwrap();
    let read = sent.last().unwrap();
    let pipeline = read.get_array("pipeline").unwrap();
    assert_eq!(
        pipeline[0]
            .as_document()
            .unwrap()
            .get_document("$match")
            .unwrap(),
        &doc! {
            "_id": "agt_fixture", "revision": revision, "status": "starting",
            "channel_reuse_cleanup_execution": {"$exists": false},
            "channel_history_seal": {"$exists": false},
            "$expr": {"$and": [
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            ]},
        }
    );
    assert_eq!(
        pipeline[1],
        doc! {"$project": {
            "_id": 1, "revision": 1, "status": 1, "op_lease": 1,
            "channel_reuse_cleanup_execution": 1, "channel_history_seal": 1,
            "startup_observed_at": "$$NOW",
        }}
        .into()
    );
    assert_eq!(pipeline[2], doc! {"$limit": 1_i64}.into());
    assert_eq!(
        read.get_document("lsid").unwrap(),
        sent[1].get_document("lsid").unwrap()
    );

    let row = observed(sent_row(&claim));
    let now = row
        .get_datetime("startup_observed_at")
        .unwrap()
        .timestamp_millis();
    for (field, wrong) in [
        ("_id", "agt_other".into()),
        ("revision", Bson::Int64(revision + 1)),
        ("status", "ready".into()),
        ("channel_reuse_cleanup_execution", Bson::Null),
        ("channel_history_seal", Bson::Null),
        ("lease_until_ms", Bson::Int64(now)),
        ("deadline_at_ms", Bson::Int64(now)),
        ("startup_observed_at", Bson::Null),
    ] {
        let mut wrong_row = row.clone();
        if field.ends_with("_ms") {
            wrong_row
                .get_document_mut("op_lease")
                .unwrap()
                .insert(field, wrong);
        } else {
            wrong_row.insert(field, wrong);
        }
        let mut reply = server(&claim);
        reply.observation = Some(wrong_row);
        let (answer, sent) = source(reply, &claim).await;
        assert_eq!(refused(answer), Answer::Superseded, "{field}");
        assert_eq!(
            steps(&sent),
            ["find agents", "find agents", "aggregate agents"],
            "{field}"
        );
    }
}

#[tokio::test]
async fn a_start_keeps_its_operation_and_receiver() {
    for bits in 0..4_u8 {
        let [operation, receiver] = [1, 2].map(|bit| bits & bit != 0);
        assert_eq!(claim_held(operation, receiver), bits == 3);
    }
    let claim = claim();
    let mut moved = server(&claim);
    let row = moved.row.as_mut().unwrap();
    row.insert("startup_receiver_epoch", 5_i64);
    let mut other = server(&claim);
    let row = other.row.as_mut().unwrap();
    let lease = row.get_document_mut("op_lease").unwrap();
    lease.insert("op_id", "other");
    for server in [moved, other] {
        let (answer, sent) = source(server, &claim).await;
        assert_eq!(refused(answer), Answer::Superseded);
        assert_eq!(sent.len(), 3);
    }
    // A receiver that no owned Agent serves is refused before the parents are read.
    let mut owned = claim.clone();
    owned.receiver_epoch = Some(4);
    let mut served = server(&claim);
    let row = served.row.as_mut().unwrap();
    row.insert("startup_receiver_epoch", 4_i64);
    let (answer, sent) = source(served, &owned).await;
    assert_eq!(refused(answer), Answer::Superseded);
    assert_eq!(sent.len(), 3);
}

#[tokio::test]
async fn an_owner_title_does_not_end_a_start() {
    for bits in 0..4_u8 {
        let [same, titled] = [1, 2].map(|bit| bits & bit != 0);
        assert_eq!(record_accepted(same, titled), bits != 0);
    }
    let claim = claim();
    for (title, published) in [("Owner", true), ("Other", false)] {
        let mut titled = claim.clone();
        titled.agent.title = Some(title.into());
        let (answer, _) = source(server(&titled), &claim).await;
        let fresh = matches!(answer.unwrap(), StartupSource::Fresh(_));
        assert_eq!(fresh, published, "{title}");
    }
}

#[tokio::test]
async fn a_released_command_ends_a_start() {
    for bits in 0..16_u8 {
        let [same, admitted, pending, hold] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let waits = same && hold && (pending || !admitted);
        assert_eq!(command_waits(same, admitted, pending, hold), waits);
    }
    let mut claim = claim();
    let receipt = command().receipt;
    claim.first_command = Some(receipt.clone());
    let with = |pending: bool, evidence: Bson| {
        let mut server = server(&claim);
        let row = server.row.as_mut().unwrap();
        row.extend(doc! {(EVIDENCE): evidence, "pending_fixture": pending});
        server
    };
    let evidence = record_bson(&receipt).unwrap();
    let (answer, _) = source(with(true, evidence.clone()), &claim).await;
    assert!(matches!(answer.unwrap(), StartupSource::Fresh(_)));
    let (answer, _) = source(with(false, evidence), &claim).await;
    assert_eq!(refused(answer), Answer::Superseded);
    let (answer, _) = source(server(&claim), &claim).await;
    assert_eq!(refused(answer), Answer::Superseded);
    let (answer, sent) = source(with(true, "damaged".into()), &claim).await;
    assert_eq!(refused(answer), Answer::Unresolved);
    assert_eq!(sent.len(), 3);
}

#[tokio::test]
async fn a_start_needs_its_claimed_parents() {
    let claim = claim();
    for missing in 0..3 {
        let mut server = server(&claim);
        server.parents.remove(missing);
        let (answer, _) = source(server, &claim).await;
        assert_eq!(refused(answer), Answer::Superseded);
    }
    let mut changed = claim.clone();
    changed.worktree.status = WorktreeStatus::Ready;
    let mut server_with = server(&claim);
    server_with.parents = rows(&changed).0;
    let (answer, sent) = source(server_with, &claim).await;
    assert_eq!(refused(answer), Answer::Superseded);
    assert_eq!(
        steps(&sent),
        [
            "find agents",
            "find agents",
            "aggregate agents",
            "find sandboxes",
            "find workspaces",
            "find worktrees",
        ]
    );
    for missed in ["sandboxes", "workspaces", "worktrees"] {
        let mut server = server(&claim);
        server.misses = Some(missed);
        let (answer, _) = source(server, &claim).await;
        assert_eq!(refused(answer), Answer::Superseded, "{missed}");
    }
}
