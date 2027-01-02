//! A witness is admitted in one transaction on its unchanged Agent before its log is staged.
use super::adoption_store::{leased, PeerLog};
use super::mongo_peer::{found, Peer};
use super::pending_adoption::{gate, opened, publication};
use cma_core_store::{
    agent_admission_errors::rules::AdmissionError,
    agent_capacity_recovery::observations::rules::{Outcome, Stage},
    agent_log_segments::{
        incarnation, publication as publications,
        transaction_scope::TransactionScope,
        writer_admission::COLLECTION as ADMISSIONS,
        writer_gate::{GateName, COLLECTION as GATES},
    },
    agent_worker_transaction::{
        adoption_witness::{identity, unavailable, State, Witness, FIELD},
        pending_adoption::{
            selection::{select, Selection, Source},
            staging::{admit_source, rules::*},
        },
    },
    DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentStatus};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, DateTime, Document};

/// The witness of the opening of this Agent.
fn witness(agent: &Agent) -> Witness {
    let mutation = publication(agent, opened(AgentStatus::Starting, AgentStatus::Ready));
    let lineage = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 32],
    };
    let operation = identity(&mutation, &lineage).ok().unwrap();
    Witness::new(agent, &mutation, lineage, operation)
        .ok()
        .unwrap()
}

fn marked(witness: &Witness) -> Document {
    doc! {FIELD: witness.document().ok().unwrap()}
}

/// The source that the selection hands out for its own admitted witness.
pub(super) async fn source(agent: &Agent) -> Box<Source> {
    let peer = Peer::start(|_| None).await;
    let log = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let mutation = publication(agent, opened(AgentStatus::Starting, AgentStatus::Ready));
    let row = marked(&witness(agent));
    let store = log.adoption(true);
    match select(&store, &row, agent, &mutation, false, None, &mut scope).await {
        Ok(Selection::Stage(source)) => source,
        _ => panic!("an admitted witness is staged again"),
    }
}

/// What the peer stores and answers during one admission.
#[derive(Clone)]
struct Stored {
    agent: Option<Document>,
    gates: Vec<Document>,
    admission: Option<Document>,
    matched: i32,
    commit: Document,
}

fn row(agent: &Agent) -> Document {
    let lease = agent.work.lease.as_ref();
    doc! {
        "_id": agent.id.as_str(), "revision": agent.revision as i64,
        "work_lease_expires_at": lease.map(|lease| lease.expires_at.clone()),
    }
}

fn unmarked(agent: &Agent) -> Stored {
    Stored {
        agent: Some(row(agent)),
        gates: vec![
            gate(GateName::Segments, agent),
            gate(GateName::CapacityRecovery, agent),
        ],
        admission: None,
        matched: 1,
        commit: doc! {"ok": 1},
    }
}

/// The gate after this Agent took its first slot.
fn claimed(agent: &Agent) -> Document {
    let operation = witness(agent).operation();
    let holder = publications::identity(agent.id.as_str(), &incarnation(agent), &operation.key);
    let mut gate = gate(GateName::Segments, agent);
    gate.insert("admission_fence", 1_i64);
    gate.insert(
        "slots",
        vec![doc! {
            "holder": holder, "fingerprint": operation.fingerprint, "fence": 1_i64,
            "expires_at": DateTime::from_millis(1),
        }],
    );
    gate
}

/// Admit the opening of this Agent. The answer names only whether it was admitted.
async fn admitted(
    agent: &Agent,
    enabled: bool,
    stored: Stored,
) -> (Result<bool, SandboxStoreError>, Vec<Document>) {
    let source = source(agent).await;
    let after = claimed(agent);
    let peer = Peer::start(move |command| {
        let name = command.keys().next()?.as_str();
        let collection = command.get_str(name).ok();
        match (name, collection) {
            ("find", Some("agents")) => found(command, stored.agent.iter().cloned().collect()),
            ("find", Some(ADMISSIONS)) => {
                found(command, stored.admission.iter().cloned().collect())
            }
            ("find", Some(GATES)) => {
                let id = command.get_document("filter").unwrap().get_str("_id").ok();
                let asked = |gate: &&Document| gate.get_str("_id").ok() == id;
                found(
                    command,
                    stored.gates.iter().filter(asked).cloned().collect(),
                )
            }
            ("update", Some("agents")) => {
                Some(doc! {"ok": 1, "n": stored.matched, "nModified": stored.matched})
            }
            ("findAndModify", _) => Some(doc! {"ok": 1, "value": after.clone()}),
            ("commitTransaction", _) => Some(stored.commit.clone()),
            _ => None,
        }
    })
    .await;
    let log = PeerLog::new(&peer);
    let answer = admit_source(&log.adoption(enabled), &source).await;
    (answer.map(|admitted| admitted.is_some()), peer.sent())
}

/// Every command after the start of the transaction, with its collection.
fn steps(sent: &[Document]) -> Vec<String> {
    let named = sent.iter().map(|command| {
        let name = command.keys().next().unwrap();
        match command.get_str(name) {
            Ok(rows) => format!("{name} {rows}"),
            Err(_) => name.clone(),
        }
    });
    let first = |step: &String| step != "find agents";
    named.skip_while(first).collect()
}

#[test]
fn a_witness_needs_an_open_work_lease() {
    let later = |expires: &str, now: &str| expires > now;
    let now = "2026-09-05T00:31:00Z";
    assert!(work_lease_open(Some("2026-09-05T00:31:01Z"), now, later));
    assert!(!work_lease_open(Some(now), now, later));
    assert!(!work_lease_open(Some("2026-09-05T00:30:59Z"), now, later));
    assert!(!work_lease_open(None, now, later));
}

#[test]
fn only_an_unchanged_witness_goes_on() {
    for earlier in [true, false] {
        for enabled in [true, false] {
            let next = if earlier && enabled {
                AdmissionStep::Admit
            } else {
                AdmissionStep::Refuse
            };
            assert_eq!(admission_step(false, earlier, enabled), next);
            assert_eq!(admission_step(true, earlier, enabled), AdmissionStep::Reuse);
        }
    }
}

#[test]
fn a_closed_gate_refuses_a_replacement() {
    assert_eq!(gate_step(true, false), GateStep::Admit);
    assert_eq!(gate_step(true, true), GateStep::Admit);
    assert_eq!(gate_step(false, false), GateStep::Skip);
    assert_eq!(gate_step(false, true), GateStep::Refuse);
}

#[test]
fn a_witness_is_replaced_as_it_was_read() {
    for permitted in [true, false] {
        assert_eq!(replaced_witness::<u8>(None, permitted), Replaced::Nothing);
    }
    let earlier = Some("earlier");
    assert_eq!(
        replaced_witness(earlier, true),
        Replaced::Witness("earlier")
    );
    assert_eq!(replaced_witness(earlier, false), Replaced::Refused);
}

#[test]
fn only_a_known_commit_is_staged() {
    let end = |admitted, count| AdmissionEnd { admitted, count };
    for (fresh, outcome) in [(true, Outcome::Committed), (false, Outcome::Replay)] {
        for (resolution, expected) in [
            (
                CommitResolution::Committed,
                end(true, Some((Stage::Admitted, outcome))),
            ),
            (
                CommitResolution::Unknown("error"),
                end(false, Some((Stage::Blocked, Outcome::Unknown))),
            ),
            (
                CommitResolution::Retry("error"),
                end(false, Some((Stage::Blocked, Outcome::KnownAbort))),
            ),
            (CommitResolution::Failed("error"), end(false, None)),
        ] {
            assert_eq!(admission_end(resolution, fresh), expected);
        }
    }
}

#[test]
fn every_error_has_its_answer() {
    let answer = |error: AdmissionError<&'static str, u8>| {
        staging_error(error, "the conflict", "the unavailable store")
    };
    assert_eq!(answer(AdmissionError::Domain("its own")), "its own");
    assert_eq!(answer(AdmissionError::AgentDuplicate), "the conflict");
    assert_eq!(answer(AdmissionError::Driver(1)), "the unavailable store");
}

#[tokio::test]
async fn a_first_admission_marks_only_the_unchanged_agent() {
    let agent = leased();
    let (answer, sent) = admitted(&agent, true, unmarked(&agent)).await;
    assert_eq!(answer, Ok(true));
    let find = |rows| format!("find {rows}");
    let update = |rows| format!("update {rows}");
    let expected = [
        find("agents"),
        find(GATES),
        find(GATES),
        find(ADMISSIONS),
        find(GATES),
        update(GATES),
        find(GATES),
        update(GATES),
        format!("insert {ADMISSIONS}"),
        update("agents"),
        find(GATES),
        format!("findAndModify {GATES}"),
        "commitTransaction".into(),
    ];
    assert_eq!(steps(&sent), expected);
    let session = sent.last().unwrap().get("lsid");
    assert!(sent.iter().all(|command| command.get("lsid") == session));

    let write = |command: &&Document| command.get_str("update").ok() == Some("agents");
    let written = sent.iter().find(write).unwrap();
    let written = written.get_array("updates").unwrap()[0].as_document();
    let written = written.unwrap();
    let lease = agent.work.lease.as_ref().unwrap();
    assert_eq!(
        written.get_document("q").unwrap(),
        &doc! {
            "_id": agent.id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "revision": agent.revision as i64, "last_seq": agent.conversation.last_seq as i64,
            "work_lease_holder": &lease.holder, "work_lease_fence": lease.fence as i64,
            "work_lease_expires_at": &lease.expires_at, FIELD: {"$exists": false},
        }
    );
    assert_eq!(
        written.get_document("u").unwrap(),
        &doc! {"$set": marked(&witness(&agent))}
    );
}

#[tokio::test]
async fn an_admitted_witness_reuses_only_its_own_admission() {
    let agent = leased();
    let (_, sent) = admitted(&agent, true, unmarked(&agent)).await;
    let insert = |command: &&Document| command.get_str("insert").ok() == Some(ADMISSIONS);
    let rows = sent.iter().find(insert).unwrap().get_array("documents");
    let admission = rows.unwrap()[0].as_document().cloned();
    let mut row = row(&agent);
    row.extend(marked(&witness(&agent)));
    let stored = Stored {
        agent: Some(row),
        admission,
        ..unmarked(&agent)
    };
    // The switch no longer matters for an admission that exists.
    let (answer, sent) = admitted(&agent, false, stored.clone()).await;
    assert_eq!(answer, Ok(true));
    assert_eq!(
        steps(&sent),
        [
            "find agents".to_owned(),
            format!("find {ADMISSIONS}"),
            format!("find {GATES}"),
            format!("findAndModify {GATES}"),
            "commitTransaction".to_owned(),
        ]
    );
    let missing = Stored {
        admission: None,
        ..stored
    };
    let (answer, sent) = admitted(&agent, true, missing).await;
    assert_eq!(answer, Err(unavailable()));
    assert_eq!(steps(&sent).last().unwrap(), "abortTransaction");
}

#[tokio::test]
async fn a_refused_admission_is_aborted() {
    let agent = leased();
    let with = |change: &dyn Fn(&mut Stored)| {
        let mut stored = unmarked(&agent);
        change(&mut stored);
        stored
    };
    let refused = || Err(unavailable());
    let mut retired = witness(&agent);
    retired.state = State::Retired;
    let mut other = row(&agent);
    other.extend(marked(&retired));
    let mut moved = row(&agent);
    moved.insert("revision", agent.revision as i64 + 1);
    for (name, enabled, stored, answer, commands) in [
        (
            "missing",
            true,
            with(&|rows| rows.agent = None),
            refused(),
            1,
        ),
        (
            "moved",
            true,
            with(&|rows| rows.agent = Some(moved.clone())),
            refused(),
            1,
        ),
        (
            "other witness",
            true,
            with(&|rows| rows.agent = Some(other.clone())),
            refused(),
            1,
        ),
        ("switched off", false, unmarked(&agent), refused(), 1),
        (
            "both gates closed",
            true,
            with(&|rows| rows.gates.clear()),
            Ok(false),
            2,
        ),
        (
            "not marked",
            true,
            with(&|rows| rows.matched = 0),
            refused(),
            10,
        ),
    ] {
        let (result, sent) = admitted(&agent, enabled, stored).await;
        assert_eq!(result, answer, "{name}");
        let steps = steps(&sent);
        assert_eq!(steps.len(), commands + 1, "{name}: {steps:?}");
        assert_eq!(steps.last().unwrap(), "abortTransaction", "{name}");
    }

    let mut ended = agent.clone();
    ended.work.lease.as_mut().unwrap().expires_at = "2026-01-01T00:00:00Z".into();
    let mut unleased = agent.clone();
    unleased.work.lease = None;
    for changed in [ended, unleased] {
        let (result, sent) = admitted(&changed, true, unmarked(&changed)).await;
        assert_eq!(result, refused());
        assert_eq!(steps(&sent), ["find agents", "abortTransaction"]);
    }
}

#[tokio::test]
async fn an_unproved_commit_admits_nothing() {
    let agent = leased();
    let stored = Stored {
        commit: doc! {
            "ok": 0, "code": 251_i32, "codeName": "NoSuchTransaction", "errmsg": "aborted",
            "errorLabels": ["TransientTransactionError"],
        },
        ..unmarked(&agent)
    };
    let (answer, sent) = admitted(&agent, true, stored).await;
    assert_eq!(answer, Err(unavailable()));
    assert_eq!(steps(&sent)[12], "commitTransaction");
}
