//! An expired adoption is retired on its unchanged source, or its transaction is aborted.
use super::adoption_witness::{admitted, starting};
use super::mongo_peer::{found, Peer};
use cma_core_store::{
    agent_log_segments::{incarnation, publication, FORMAT, PUBLICATIONS},
    agent_worker_transaction::{
        adoption_witness::{unavailable, State, Witness, FIELD},
        pending_adoption::retirement::{retire_expired, rules::*},
    },
    work_schema::envelope::query,
    DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentWorkLease};
use mongodb::bson::{doc, Document};

const NOW: &str = "2026-09-05T00:31:00Z";

/// A starting Agent whose operation ended one second after the epoch.
fn overdue() -> Agent {
    let mut agent = starting();
    let mut lease = agent.operation_lease().unwrap().clone();
    lease.lease_until_ms = 1_000;
    lease.deadline_at_ms = 6_000;
    agent.hydrate_operation_lease(Some(lease));
    agent.work.lease = Some(AgentWorkLease {
        holder: "work holder".into(),
        fence: 5,
        expires_at: "1970-01-01T00:00:02Z".into(),
    });
    agent
}

/// The peer's row carries the revision and may drop the work lease.
pub(super) fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = overdue();
    agent.revision =
        row.get_i64("revision")
            .map_err(|_| SandboxStoreError::Corrupt("agent fixture".into()))? as u64;
    if row.contains_key("work_lease_missing") {
        agent.work.lease = None;
    }
    Ok(agent)
}

fn witness() -> Witness {
    admitted(&overdue())
}

pub(super) fn stored() -> Document {
    let agent = overdue();
    doc! {
        "_id": agent.id.as_str(), "revision": agent.revision as i64,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        FIELD: witness().document().ok().unwrap(),
    }
}

fn with(field: &str, value: impl Into<mongodb::bson::Bson>) -> Document {
    let mut row = stored();
    row.insert(field, value);
    row
}

/// What the peer answers for the Agent, its receipt, the write and the commit.
struct Answers {
    agent: Option<Document>,
    receipt: Option<Document>,
    matched: i32,
    commit: Document,
}

impl Default for Answers {
    fn default() -> Self {
        Self {
            agent: Some(stored()),
            receipt: None,
            matched: 1,
            commit: doc! {"ok": 1},
        }
    }
}

async fn retired(
    row: &Document,
    now: &str,
    answers: Answers,
) -> (Result<bool, SandboxStoreError>, Vec<Document>) {
    let peer = Peer::start(move |command| match command.keys().next()?.as_str() {
        "find" => match command.get_str("find").unwrap() {
            "agents" => found(command, answers.agent.iter().cloned().collect()),
            PUBLICATIONS => found(command, answers.receipt.iter().cloned().collect()),
            _ => None,
        },
        "update" => Some(doc! {"ok": 1, "n": answers.matched, "nModified": answers.matched}),
        "commitTransaction" => Some(answers.commit.clone()),
        _ => None,
    })
    .await;
    let answer = retire_expired(&peer.store(), row, &overdue(), read_agent, now).await;
    (answer, peer.sent())
}

/// The commands on the Agent and its receipt, and the end of the transaction.
fn steps(sent: &[Document]) -> Vec<String> {
    sent.iter()
        .filter_map(|command| {
            let name = command.keys().next().unwrap();
            match command.get_str(name) {
                Ok(rows) if rows == "agents" || rows == PUBLICATIONS => {
                    Some(format!("{name} {rows}"))
                }
                _ if name.ends_with("Transaction") => Some(name.clone()),
                _ => None,
            }
        })
        .collect()
}

#[test]
fn only_an_expired_admission_is_retired() {
    for state in [State::Admitted, State::Published, State::Retired] {
        for expired in [true, false] {
            for live in [true, false] {
                let due = state == State::Admitted && expired && !live;
                assert_eq!(retirement_due(state, expired, live), due);
            }
        }
    }
}

#[test]
fn a_changed_source_is_never_retired() {
    use RetainedSource as Source;
    let facts = [None, Some(false), Some(true)];
    for segmented in facts {
        for unchanged in facts {
            let other = retained_source(false, segmented, unchanged);
            assert_eq!(other, Source::Changed);
            let expected = match (segmented, unchanged) {
                (None, _) => Source::FormatUnreadable,
                (Some(false), None) => Source::SourceUnreadable,
                (Some(false), Some(true)) => Source::Unchanged,
                _ => Source::Changed,
            };
            assert_eq!(retained_source(true, segmented, unchanged), expected);
        }
    }
}

#[test]
fn every_position_fits_its_stored_number() {
    let last = i64::MAX as u64;
    assert_eq!(retired_position(1, 2, Some(3)), Some((1, 2, 3)));
    let ends = retired_position(last, last, Some(last));
    assert_eq!(ends, Some((i64::MAX, i64::MAX, i64::MAX)));
    for (revision, sequence, fence) in [
        (last + 1, 2, Some(3)),
        (1, last + 1, Some(3)),
        (1, 2, Some(last + 1)),
        (1, 2, None),
    ] {
        assert_eq!(retired_position(revision, sequence, fence), None);
    }
}

#[test]
fn only_a_commit_proves_the_retirement() {
    assert_eq!(retired_by::<u8>(CommitResolution::Committed), Some(true));
    assert_eq!(retired_by(CommitResolution::Retry(1)), Some(false));
    assert_eq!(retired_by(CommitResolution::Unknown(2)), None);
    assert_eq!(retired_by(CommitResolution::Failed(3)), None);
}

#[tokio::test]
async fn an_expired_witness_is_retired_in_one_transaction() {
    let (answer, sent) = retired(&stored(), NOW, Answers::default()).await;
    assert!(answer.unwrap());
    assert_eq!(
        steps(&sent),
        [
            "find agents",
            "find agent_log_publications",
            "update agents",
            "commitTransaction"
        ]
    );
    let agent = overdue();
    let named = |name: &str, rows: &str| {
        let found = sent
            .iter()
            .find(|command| command.get_str(name).ok() == Some(rows));
        found.unwrap()
    };
    let read = named("find", "agents");
    let receipt = named("find", PUBLICATIONS);
    let write = named("update", "agents");
    for command in [receipt, write, sent.last().unwrap()] {
        assert_eq!(command.get("lsid"), read.get("lsid"));
        assert_eq!(command.get("txnNumber"), read.get("txnNumber"));
    }
    let own = doc! {"_id": agent.id.as_str()};
    assert_eq!(read.get_document("filter").unwrap(), &own);
    let witness = witness();
    let id = publication::identity(
        agent.id.as_str(),
        &incarnation(&agent),
        &witness.operation().key,
    );
    assert_eq!(receipt.get_document("filter").unwrap(), &doc! {"_id": id});

    let updates = write.get_array("updates").unwrap();
    assert_eq!(updates.len(), 1);
    let update = updates[0].as_document().unwrap();
    let revision = agent.revision as i64;
    let filter = query(doc! {
        "_id": agent.id.as_str(), FIELD: witness.document().ok().unwrap(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision, "record.revision": revision,
        "last_seq": 9_i64, "record.conversation.last_seq": 9_i64,
        "work_lease_fence": 5_i64, "work_lease_holder": "work holder",
        "work_lease_expires_at": "1970-01-01T00:00:02Z",
        "$expr": {"$not": [witness.lease_server_expression()]},
    });
    assert_eq!(update.get_document("q").unwrap(), &filter);
    let mut closed = witness.clone();
    closed.state = State::Retired;
    let set = doc! {"$set": {FIELD: closed.document().ok().unwrap()}};
    assert_eq!(update.get_document("u").unwrap(), &set);
}

#[tokio::test]
async fn an_early_or_settled_witness_sends_nothing() {
    let in_state = |state| {
        let mut witness = witness();
        witness.state = state;
        doc! {FIELD: witness.document().ok().unwrap()}
    };
    let live = doc! {FIELD: admitted(&starting()).document().ok().unwrap()};
    for (name, row, now) in [
        ("published", in_state(State::Published), NOW),
        ("retired", in_state(State::Retired), NOW),
        ("absent", doc! {}, NOW),
        ("before its end", stored(), "1970-01-01T00:00:00Z"),
        ("live", live, "2100-01-02T00:00:00Z"),
    ] {
        let (answer, sent) = retired(&row, now, Answers::default()).await;
        assert!(!answer.unwrap(), "{name}");
        assert!(sent.is_empty(), "{name}");
    }
    let damaged = doc! {FIELD: "damaged"};
    let (answer, sent) = retired(&damaged, NOW, Answers::default()).await;
    assert_eq!(answer, Err(unavailable()));
    assert!(sent.is_empty());
}

#[tokio::test]
async fn an_unwritten_retirement_is_aborted() {
    assert!(retirement_written(Some(true)));
    assert!(!retirement_written(Some(false)));
    assert!(!retirement_written(None));

    let mut other = witness().document().ok().unwrap();
    let fence = other.get_i64("fence").unwrap() + 1;
    let key = other.get_str("key").unwrap().rsplit_once(':').unwrap().0;
    let key = format!("{key}:{fence}");
    other.insert("fence", fence);
    other.insert("key", key);
    let mixed = with("agent_log_format", FORMAT);
    let mut segmented = mixed.clone();
    segmented.insert("document_schema_version", 2_i64);
    segmented.insert("agent_log_incarnation", "a".repeat(64));
    segmented.insert("agent_log_head_revision", 1_i64);
    let mut bare = stored();
    bare.remove(FIELD);
    let changed = Ok(false);
    let failed = Err(unavailable());
    for (name, agent, answer) in [
        ("missing", None, &failed),
        ("unreadable", Some(with("revision", "seven")), &failed),
        ("damaged", Some(with(FIELD, "damaged")), &failed),
        ("mixed format", Some(mixed), &failed),
        ("segmented", Some(segmented), &changed),
        ("without witness", Some(bare), &changed),
        ("other witness", Some(with(FIELD, other)), &changed),
        ("later revision", Some(with("revision", 99_i64)), &changed),
    ] {
        let answers = Answers {
            agent,
            ..Answers::default()
        };
        let (result, sent) = retired(&stored(), NOW, answers).await;
        assert_eq!(&result, answer, "{name}");
        assert_eq!(steps(&sent), ["find agents", "abortTransaction"], "{name}");
    }

    let answers = Answers {
        matched: 0,
        ..Answers::default()
    };
    let (result, sent) = retired(&stored(), NOW, answers).await;
    assert_eq!(result, changed);
    assert_eq!(
        steps(&sent)[2..],
        ["update agents".to_owned(), "abortTransaction".to_owned()]
    );
}

#[tokio::test]
async fn a_receipt_ends_the_retirement() {
    assert!(unpublished::<u8>(None));
    assert!(!unpublished(Some(1)));
    let published = Answers {
        receipt: Some(doc! {"_id": "receipt"}),
        ..Answers::default()
    };
    let unleased = Answers {
        agent: Some(with("work_lease_missing", true)),
        ..Answers::default()
    };
    let (answer, sent) = retired(&stored(), NOW, published).await;
    assert_eq!(answer, Err(unavailable()));
    let reads = [
        "find agents",
        "find agent_log_publications",
        "abortTransaction",
    ];
    assert_eq!(steps(&sent), reads);
    // Another lease changes the source, so it ends before the receipt is read.
    let (answer, sent) = retired(&stored(), NOW, unleased).await;
    assert_eq!(answer, Ok(false));
    assert_eq!(steps(&sent), ["find agents", "abortTransaction"]);
}

#[tokio::test]
async fn an_aborted_commit_retires_nothing() {
    let answers = Answers {
        commit: doc! {
            "ok": 0, "code": 251_i32, "codeName": "NoSuchTransaction", "errmsg": "aborted",
            "errorLabels": ["TransientTransactionError"],
        },
        ..Answers::default()
    };
    let (answer, sent) = retired(&stored(), NOW, answers).await;
    assert_eq!(answer, Ok(false));
    assert_eq!(steps(&sent)[2], "update agents");
    assert_eq!(steps(&sent)[3], "commitTransaction");
}
