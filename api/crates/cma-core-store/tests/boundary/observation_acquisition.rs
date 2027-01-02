//! One acquisition of read custody against a scripted database.
use super::{
    inspection_settlement::driver_error,
    mongo_peer::{found, Peer},
    retained_decisions,
};
use cma_core_store::{
    agent_observation_lease::{
        acquisition::{
            acquire, failure_name, refused, rules::*, AcquisitionError, AcquisitionSource,
            MemberWrite, ObservationClaim,
        },
        custody::ObservationDestinationError,
        read,
    },
    sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts,
    transaction_terminal::{AdmittedTransaction, GuardedSession},
};
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{Member, Membership, OwnershipError},
    ids::AgentId,
    sandbox::{
        agent_observation::AgentObservationToken, store::SandboxStoreError, Agent, AgentReadError,
    },
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Bson, DateTime, Document},
    error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::Duration,
};
use tokio::time::Instant;

pub(super) const CREATED: &str = "1970-01-01T00:00:01Z";
pub(super) const LEASES: &str = "agent_read_observers_v1";
pub(super) const MEMBERS: &str = "members";
pub(super) const AGENTS: &str = "agents";
pub(super) const OLD: &str = "old-member";
pub(super) const NEW: &str = "new-member";

pub(super) fn lease(instance: &str, epoch: i64, live: bool) -> Document {
    doc! {
        "_id": "agt_fixture", "document_schema_version": 1_i64, "created_at": CREATED,
        "instance_id": instance, "epoch": epoch, "expires_at": DateTime::from_millis(9000),
        "next_refresh_at": DateTime::from_millis(0), "round": "", "lease_is_live": live,
    }
}

fn held(epoch: i64) -> Document {
    let mut row = lease(NEW, epoch, true);
    row.insert("expires_at", DateTime::from_millis(16_000));
    row.insert("next_refresh_at", DateTime::from_millis(2_000));
    row
}

pub(super) fn token(instance: &str, epoch: i64) -> AgentObservationToken {
    read(&lease(instance, epoch, true)).unwrap().token
}

pub(super) fn member(instance: &str, live: bool, draining: bool) -> Document {
    doc! {"_id": instance, "protocol": 1_i64, "draining": draining, "member_is_live": live}
}

fn refusal(code: i32, name: &str, label: &str) -> Document {
    doc! {"ok": 0, "code": code, "codeName": name, "errmsg": name, "errorLabels": [label]}
}

/// What the database holds and how it answers.
#[derive(Clone)]
pub(super) struct Stage {
    pub(super) lease: Option<Document>,
    pub(super) members: Vec<Document>,
    pub(super) winner: Option<Document>,
    /// Override the postimage to exercise the acquisition verification.
    pub(super) written: Option<Document>,
    /// The first attempts whose write of the Agent meets this answer.
    pub(super) failing: usize,
    pub(super) failure: Document,
    pub(super) fenced: i32,
    pub(super) commit: Document,
}

impl Stage {
    /// A stored lease and a new member that serves reads.
    pub(super) fn with(lease: Option<Document>) -> Self {
        Self {
            lease,
            members: vec![member(NEW, true, false)],
            winner: None,
            written: None,
            failing: 0,
            failure: refusal(112, "WriteConflict", "TransientTransactionError"),
            fenced: 1,
            commit: doc! {"ok": 1},
        }
    }

    pub(super) fn answer(&self, attempts: &AtomicUsize, command: &Document) -> Option<Document> {
        let name = command.keys().next()?.as_str();
        match (name, command.get_str(name).unwrap_or_default()) {
            ("aggregate", LEASES) => {
                attempts.fetch_add(1, Ordering::SeqCst);
                found(command, self.lease.iter().cloned().collect())
            }
            ("aggregate", MEMBERS) => {
                let first = command.get_array("pipeline").unwrap()[0].as_document();
                let wanted = first.unwrap().get_document("$match").unwrap().get("_id");
                let rows = self.members.iter().filter(|row| row.get("_id") == wanted);
                found(command, rows.cloned().collect())
            }
            ("findAndModify", AGENTS) if attempts.load(Ordering::SeqCst) <= self.failing => {
                Some(self.failure.clone())
            }
            ("findAndModify", AGENTS) => {
                let record = record_bson(&retained_decisions::agent()).unwrap();
                Some(doc! {"ok": 1, "value": {"record": record}})
            }
            ("findAndModify", LEASES) => {
                let epoch = command
                    .get_document("query")
                    .unwrap()
                    .get_i64("epoch")
                    .unwrap();
                let mut value = self.written.clone().unwrap_or_else(|| {
                    let update = command.get_array("update").unwrap()[0]
                        .as_document()
                        .unwrap()
                        .get_document("$set")
                        .unwrap();
                    let mut row = held(epoch + 1);
                    row.insert("instance_id", update.get_str("instance_id").unwrap());
                    row
                });
                value.insert("lease_write_time", DateTime::from_millis(1000));
                Some(doc! {"ok": 1, "value": value})
            }
            ("find", LEASES) => found(command, self.winner.iter().cloned().collect()),
            ("update", MEMBERS) => Some(doc! {"ok": 1, "n": self.fenced, "nModified": self.fenced}),
            ("commitTransaction", _) => Some(self.commit.clone()),
            _ => None,
        }
    }

    async fn claim(self, replace: Option<AgentObservationToken>) -> Seen {
        self.claim_until(replace, Instant::now() + Duration::from_secs(20))
            .await
    }

    async fn claim_until(self, replace: Option<AgentObservationToken>, until: Instant) -> Seen {
        let attempts = AtomicUsize::new(0);
        let peer = Peer::start(move |command| self.answer(&attempts, command)).await;
        let source = Source::new(peer);
        let core = source.peer.store();
        let id = AgentId("agt_fixture".into());
        let claim = ObservationClaim {
            id: &id,
            created_at: CREATED,
            instance: NEW,
            replace: replace.as_ref(),
        };
        let acquisition = AcquisitionSource {
            store: &source,
            core: &core,
            members: MEMBERS,
            read_agent,
            read_member,
            membership,
            open,
            observe_member_write,
        };
        let answer = acquire(&acquisition, claim, until).await;
        Seen {
            answer: answer.map_err(reason),
            sent: source.peer.sent(),
            opened: source.opened.into_inner().unwrap(),
            fenced: source.fenced.into_inner().unwrap(),
        }
    }
}

pub(super) fn reason(error: ObservationDestinationError) -> String {
    match error {
        ObservationDestinationError::MemberUnavailable => "member".into(),
        ObservationDestinationError::Dependency(AgentReadError::Unavailable(text)) => text,
        ObservationDestinationError::Dependency(other) => panic!("another refusal: {other:?}"),
    }
}

/// The answer, the commands, the admitted members of each attempt and the observed member writes.
struct Seen {
    answer: Result<Document, String>,
    sent: Vec<Document>,
    opened: Vec<Vec<String>>,
    fenced: Vec<(&'static str, String)>,
}

impl Seen {
    fn names(&self) -> Vec<String> {
        let named = |command: &Document| {
            let name = command.keys().next().unwrap();
            match command.get_str(name) {
                Ok(collection) => format!("{name} {collection}"),
                Err(_) => name.clone(),
            }
        };
        self.sent.iter().map(named).collect()
    }

    fn command(&self, name: &str) -> &Document {
        let index = self.names().iter().position(|sent| sent == name);
        &self.sent[index.unwrap_or_else(|| panic!("{name} was not sent"))]
    }

    fn sent(&self, name: &str) -> usize {
        self.names().iter().filter(|sent| *sent == name).count()
    }

    fn refused(&self, text: &str) {
        assert_eq!(self.answer, Err(format!("read observation: {text}")));
    }
}

/// The application of these tests: its database and what it was asked for.
pub(super) struct Source {
    pub(super) peer: Peer,
    pub(super) opened: Mutex<Vec<Vec<String>>>,
    fenced: Mutex<Vec<(&'static str, String)>>,
}

impl Source {
    pub(super) fn new(peer: Peer) -> Self {
        Self {
            peer,
            opened: Mutex::default(),
            fenced: Mutex::default(),
        }
    }
}

pub(super) fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    deserialize_from_bson(row.get("record").cloned().unwrap_or(Bson::Null))
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) fn read_member(row: &Document) -> Result<Member, OwnershipError> {
    Ok(Member {
        instance_id: row.get_str("_id").unwrap().into(),
        protocol: row.get_i64("protocol").unwrap() as u32,
        relay_address: String::new(),
        expires_at_ms: 0,
        draining: row.get_bool("draining").unwrap(),
        owned_agents: 0,
        max_owned_agents: 1,
    })
}

/// At the time 1000 only the new member serves reads.
fn membership(_: &Source) -> BoxFuture<'_, Result<Membership, AgentReadError>> {
    let serving = read_member(&member(NEW, true, false)).unwrap();
    let members = vec![Member {
        expires_at_ms: 9000,
        ..serving
    }];
    Box::pin(async move {
        Ok(Membership {
            now_ms: 1000,
            members,
        })
    })
}

pub(super) fn open<'a>(
    source: &'a Source,
    members: &'a [&'a str],
    _: Instant,
) -> BoxFuture<'a, Result<(GuardedSession, Option<AdmittedTransaction>), AgentReadError>> {
    Box::pin(async move {
        let members = members.iter().map(|member| (*member).to_owned()).collect();
        source.opened.lock().unwrap().push(members);
        let session = source.peer.client.start_session().await.unwrap();
        Ok((GuardedSession::from(session), None))
    })
}

pub(super) fn observe_member_write<'a>(
    source: &Source,
    operation: &'static str,
    member: &str,
    _: &Document,
    write: MemberWrite<'a>,
) -> MemberWrite<'a> {
    let mut fenced = source.fenced.lock().unwrap();
    fenced.push((operation, member.into()));
    write
}

#[test]
fn the_waits_double_from_ten_milliseconds() {
    assert_eq!(
        retirement_receipt_attempts().map(acquisition_delay),
        [None, Some(10), Some(20), Some(40), Some(80)]
    );
}

#[tokio::test]
async fn an_aborted_attempt_is_repeated_until_the_end() {
    let mut stage = Stage::with(None);
    stage.failing = 2;
    let seen = stage.clone().claim(None).await;
    assert_eq!(seen.answer.as_ref().unwrap(), &held(1));
    assert_eq!(seen.opened, vec![Vec::<String>::new(); 3]);
    assert_eq!(seen.sent("abortTransaction"), 2);
    assert_eq!(seen.sent("commitTransaction"), 1);
    assert_eq!(seen.sent("find agent_read_observers_v1"), 2);

    stage.failing = usize::MAX;
    let seen = stage.clone().claim(None).await;
    seen.refused("observation acquisition contention");
    assert_eq!(
        (seen.opened.len(), seen.sent("find agent_read_observers_v1")),
        (5, 4)
    );
    assert_eq!(seen.sent("commitTransaction"), 0);

    let seen = stage.clone().claim_until(None, Instant::now()).await;
    seen.refused("observation acquisition contention");
    assert_eq!(
        (seen.opened.len(), seen.sent("find agent_read_observers_v1")),
        (1, 0)
    );

    stage.failure = refusal(13, "Unauthorized", "Other");
    let seen = stage.claim(None).await;
    assert!(seen.answer.as_ref().unwrap_err().contains("Unauthorized"));
    assert_eq!((seen.opened.len(), seen.sent("abortTransaction")), (1, 1));
}

#[tokio::test]
async fn a_usable_winner_ends_the_repetition() {
    let mut stage = Stage::with(None);
    stage.failing = 1;
    let winner = lease(NEW, 7, true);
    stage.winner = Some(winner.clone());
    let seen = stage.clone().claim(None).await;
    assert_eq!(seen.answer.as_ref().unwrap(), &winner);
    assert_eq!(seen.opened.len(), 1);
    assert_eq!(
        seen.command("find agent_read_observers_v1")
            .get_document("filter")
            .unwrap(),
        &doc! {"_id": "agt_fixture", "$expr": {"$gt": ["$expires_at", "$$NOW"]}}
    );

    // Its member serves no reads, or the lease ended on the clock of the membership.
    let mut ended = winner.clone();
    ended.insert("expires_at", DateTime::from_millis(1000));
    for unusable in [lease(OLD, 7, true), ended] {
        stage.winner = Some(unusable);
        let seen = stage.clone().claim(None).await;
        assert_eq!(seen.answer.as_ref().unwrap(), &held(1));
        assert_eq!(seen.opened.len(), 2);
    }

    let mut foreign = winner;
    foreign.insert("created_at", "1970-01-01T00:00:02Z");
    stage.winner = Some(foreign);
    let seen = stage.claim(None).await;
    seen.refused("read custody incarnation changed");
    assert_eq!(seen.opened.len(), 1);
}

#[test]
fn every_failure_of_an_attempt_has_its_name() {
    let driver = |labels: &[&str]| AcquisitionError::from(driver_error(112, labels));
    let both = [
        TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    ];
    let refusal = || AcquisitionError::from(AgentReadError::Unavailable("kept text".into()));
    let names = [
        (refusal(), AcquisitionFailure::Read, false),
        (
            AcquisitionError::MemberUnavailable,
            AcquisitionFailure::MemberUnavailable,
            false,
        ),
        (driver(&both[..1]), AcquisitionFailure::Aborted, true),
        (driver(&both[1..]), AcquisitionFailure::Driver, false),
        (driver(&both), AcquisitionFailure::Driver, false),
        (driver(&[]), AcquisitionFailure::Driver, false),
    ];
    for (error, name, repeats) in names {
        assert_eq!(failure_name(&error), name, "{error:?}");
        assert_eq!(acquisition_repeats(name), repeats, "{error:?}");
    }
    assert_eq!(reason(refused(refusal())), "kept text");
    assert_eq!(
        reason(refused(AcquisitionError::MemberUnavailable)),
        "member"
    );
    let text = reason(refused(driver(&[])));
    assert!(text.starts_with("read observation: ") && text.contains("synthetic"));
}

#[tokio::test]
async fn an_unknown_commit_gives_no_custody() {
    let mut stage = Stage::with(None);
    for (commit, attempts) in [
        (
            refusal(50, "MaxTimeMSExpired", "UnknownTransactionCommitResult"),
            1,
        ),
        (refusal(13, "Unauthorized", "Other"), 1),
        (
            refusal(251, "NoSuchTransaction", "TransientTransactionError"),
            5,
        ),
    ] {
        stage.commit = commit;
        let seen = stage.clone().claim(None).await;
        assert!(seen.answer.is_err());
        assert_eq!(seen.opened.len(), attempts, "{:?}", seen.answer);
    }
}

#[tokio::test]
async fn a_named_lease_is_never_created_again() {
    let seen = Stage::with(None).claim(Some(token(OLD, 3))).await;
    seen.refused("read custody disappeared");
    assert_eq!(seen.sent("insert agent_read_observers_v1"), 0);
    assert_eq!(seen.names().last().unwrap(), "abortTransaction");
}

#[tokio::test]
async fn a_first_lease_starts_empty() {
    let seen = Stage::with(None).claim(None).await;
    assert_eq!(seen.answer.as_ref().unwrap(), &held(1));
    let rows = seen
        .command("insert agent_read_observers_v1")
        .get_array("documents")
        .unwrap();
    assert_eq!(
        rows,
        &vec![Bson::Document(doc! {
            "_id": "agt_fixture", "document_schema_version": 1_i64, "created_at": CREATED,
            "instance_id": NEW, "epoch": 0_i64, "expires_at": DateTime::from_millis(0),
            "next_refresh_at": DateTime::from_millis(0), "round": "",
        })]
    );
    assert_eq!(
        seen.names(),
        [
            "aggregate agent_read_observers_v1",
            "findAndModify agents",
            "insert agent_read_observers_v1",
            "aggregate members",
            "findAndModify agent_read_observers_v1",
            "commitTransaction"
        ]
    );
}

#[tokio::test]
async fn a_foreign_or_full_lease_is_refused() {
    let mut foreign = lease(OLD, 3, false);
    foreign.insert("created_at", "1970-01-01T00:00:02Z");
    for refused in [foreign, lease(OLD, i64::MAX, false)] {
        let seen = Stage::with(Some(refused)).claim(None).await;
        seen.refused("read custody incarnation or epoch changed");
        assert_eq!(seen.sent("aggregate members"), 0);
    }
    let last = Stage::with(Some(lease(OLD, i64::MAX - 1, false)));
    assert!(last.claim(None).await.answer.is_ok());
}

#[tokio::test]
async fn a_live_lease_is_kept() {
    let stored = lease(OLD, 3, true);
    for replace in [None, Some(token(OLD, 2)), Some(token(NEW, 3))] {
        let seen = Stage::with(Some(stored.clone())).claim(replace).await;
        assert_eq!(seen.answer.as_ref().unwrap(), &stored);
        assert_eq!(seen.sent("aggregate members"), 0);
        assert_eq!(seen.sent("findAndModify agent_read_observers_v1"), 0);
        assert_eq!(seen.sent("commitTransaction"), 1);
    }
}

#[tokio::test]
async fn a_takeover_asks_the_former_holder() {
    let stored = lease(OLD, 3, true);
    let mut stage = Stage::with(Some(stored.clone()));
    // A holder that is not registered needs no fence.
    let seen = stage.clone().claim(Some(token(OLD, 3))).await;
    assert_eq!(seen.answer.as_ref().unwrap(), &held(4));
    assert_eq!(
        seen.fenced,
        [("observation_takeover_destination", NEW.to_owned())]
    );

    stage.members.push(member(OLD, true, false));
    let seen = stage.claim(Some(token(OLD, 3))).await;
    assert_eq!(seen.answer.as_ref().unwrap(), &stored);
    assert!(seen.fenced.is_empty());
    assert_eq!(seen.sent("findAndModify agent_read_observers_v1"), 0);
}

#[tokio::test]
async fn a_takeover_fences_both_members() {
    for (live, draining) in [(true, true), (false, false)] {
        let mut stage = Stage::with(Some(lease(OLD, 3, true)));
        stage.members.push(member(OLD, live, draining));
        let seen = stage.claim(Some(token(OLD, 3))).await;
        assert_eq!(seen.answer.as_ref().unwrap(), &held(4));
        assert_eq!(seen.opened, [[OLD.to_owned(), NEW.to_owned()]]);
        assert_eq!(
            seen.fenced,
            [
                ("observation_takeover_source", OLD.to_owned()),
                ("observation_takeover_destination", NEW.to_owned())
            ]
        );
        let fences: Vec<_> = seen
            .sent
            .iter()
            .filter(|command| command.get_str("update").is_ok())
            .map(|command| command.get_array("updates").unwrap()[0].clone())
            .collect();
        let fence = |instance: &str, state: Document| {
            Bson::Document(doc! {
                "q": {"_id": instance, "protocol": 1_i64, "$expr": state},
                "u": {"$inc": {"effect_revision": 1_i64}},
            })
        };
        assert_eq!(
            fences,
            [
                fence(
                    OLD,
                    doc! {"$or": [
                        {"$eq": ["$draining", true]}, {"$lte": ["$expires_at", "$$NOW"]}
                    ]}
                ),
                fence(
                    NEW,
                    doc! {"$and": [
                        {"$eq": ["$draining", false]}, {"$gt": ["$expires_at", "$$NOW"]}
                    ]}
                ),
            ]
        );
        let query = seen
            .command("findAndModify agent_read_observers_v1")
            .get_document("query")
            .unwrap();
        assert_eq!(
            query.get_document("$expr").unwrap(),
            &doc! {"$lte": ["$next_refresh_at", {"$add": ["$$NOW", 15_000_i64]}]}
        );
    }
}

#[tokio::test]
async fn a_member_that_does_not_serve_gets_no_custody() {
    for members in [
        vec![],
        vec![member(NEW, false, false)],
        vec![member(NEW, true, true)],
    ] {
        for (stored, replace) in [
            (lease(OLD, 3, false), None),
            (lease(OLD, 3, true), Some(token(OLD, 3))),
        ] {
            let mut stage = Stage::with(Some(stored));
            stage.members = members.clone();
            let seen = stage.claim(replace).await;
            assert_eq!(seen.answer, Err("member".into()));
            assert!(seen.fenced.is_empty());
            assert_eq!(seen.opened.len(), 1);
            assert_eq!(seen.sent("findAndModify agent_read_observers_v1"), 0);
            assert_eq!(seen.names().last().unwrap(), "abortTransaction");
        }
    }
}

#[tokio::test]
async fn another_protocol_is_refused() {
    let mut newer = member(NEW, true, false);
    newer.insert("protocol", 2_i64);
    let mut stage = Stage::with(Some(lease(OLD, 3, false)));
    stage.members = vec![newer];
    let seen = stage.claim(None).await;
    seen.refused("incompatible observation member");
}

#[tokio::test]
async fn a_changed_member_is_not_fenced() {
    let mut stage = Stage::with(Some(lease(OLD, 3, true)));
    stage.fenced = 0;
    let seen = stage.claim(Some(token(OLD, 3))).await;
    assert_eq!(seen.answer, Err("member".into()));
    assert_eq!(seen.sent("update members"), 1);
    assert_eq!(seen.sent("findAndModify agent_read_observers_v1"), 0);
}

#[tokio::test]
async fn an_ended_lease_goes_to_the_new_member() {
    let seen = Stage::with(Some(lease(OLD, 3, false))).claim(None).await;
    assert_eq!(seen.answer.as_ref().unwrap(), &held(4));
    assert!(seen.fenced.is_empty());
    let source = seen.command("findAndModify agents");
    assert_eq!(
        source.get_document("query").unwrap(),
        &doc! {"_id": "agt_fixture", "record.created_at": CREATED}
    );
    assert_eq!(
        source.get_document("update").unwrap(),
        &doc! {"$inc": {"resource_share_guard": 1_i64}}
    );
    let written = seen.command("findAndModify agent_read_observers_v1");
    assert_eq!(
        written.get_document("query").unwrap(),
        &doc! {
            "_id": "agt_fixture", "created_at": CREATED, "instance_id": OLD, "epoch": 3_i64,
            "document_schema_version": 1_i64,
            "$expr": {"$and": [
                {"$lte": ["$next_refresh_at", {"$add": ["$$NOW", 15_000_i64]}]},
                {"$lte": ["$expires_at", "$$NOW"]},
            ]},
        }
    );
    assert_eq!(
        written.get_array("update").unwrap(),
        &vec![Bson::Document(doc! {"$set": {
            "document_schema_version": 1_i64,
            "created_at": CREATED,
            "instance_id": NEW,
            "epoch": {"$add": [{"$ifNull": ["$epoch", 0_i64]}, 1_i64]},
            "expires_at": {"$add": ["$$NOW", 15_000_i64]},
            "next_refresh_at": {"$max": [
                {"$ifNull": ["$next_refresh_at", "$$NOW"]}, {"$add": ["$$NOW", 1000_i64]}
            ]},
            "round": "",
        }})]
    );
}

#[tokio::test]
async fn an_acquired_lease_names_the_exact_successor_and_member() {
    let cases = [
        ("_id", Bson::String("agt_foreign".into())),
        ("created_at", Bson::String("1970-01-01T00:00:02Z".into())),
        ("instance_id", Bson::String(OLD.into())),
        ("epoch", Bson::Int64(3)),
        ("round", Bson::String("7".into())),
    ];
    for (field, value) in cases {
        let mut stage = Stage::with(Some(lease(OLD, 3, false)));
        let mut returned = held(4);
        returned.insert(field, value);
        stage.written = Some(returned);
        let seen = stage.claim(None).await;
        seen.refused("observation acquisition changed its postimage");
        assert_eq!(seen.sent("abortTransaction"), 1);
        assert_eq!(seen.sent("commitTransaction"), 0);
    }
}

#[tokio::test]
async fn the_acquired_lease_has_the_servers_clock_bounds() {
    for (field, milliseconds) in [
        ("expires_at", 15_999),
        ("next_refresh_at", 1_999),
        ("next_refresh_at", 2_001),
    ] {
        let mut stage = Stage::with(Some(lease(OLD, 3, false)));
        let mut returned = held(4);
        returned.insert(field, DateTime::from_millis(milliseconds));
        stage.written = Some(returned);
        let seen = stage.claim(None).await;
        seen.refused("observation acquisition changed its clock bounds");
        assert_eq!(seen.sent("abortTransaction"), 1);
        assert_eq!(seen.sent("commitTransaction"), 0);
    }
}
