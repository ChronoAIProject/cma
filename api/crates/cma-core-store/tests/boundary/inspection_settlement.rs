//! A confirmation is repeated only after a known abort, and an unknown commit is read back.
use super::{
    agent_inspection_park::confirmation,
    mongo_peer::{found, Peer},
    transaction_terminal::permit,
};
use cma_core_store::{
    agent_inspection_park::settlement::{
        rules::*, settle_confirmation, AdmittedSession, ClaimedPark,
    },
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    sandbox_transactions::ApplyError,
    transaction_terminal::{
        guarded::admitted_permit_id,
        publication::{publication_scope, PublicationFence},
        AdmittedTransaction, GuardedSession,
    },
};
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use layer2_core::{agent_ownership::OwnershipError, sandbox::store::SandboxStoreError, AgentId};
use mongodb::{
    bson::{doc, Document},
    error::{
        Error, ErrorKind, WriteConcernError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    },
    ClientSession,
};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

const TRANSIENT: &[&str] = &[TRANSIENT_TRANSACTION_ERROR];
const UNKNOWN: &[&str] = &[UNKNOWN_TRANSACTION_COMMIT_RESULT];

pub(super) fn driver_error(code: i32, labels: &[&str]) -> Error {
    let concern: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
        "code": code, "codeName": "WriteConflict", "errmsg": "synthetic",
        "errorLabels": labels,
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
}

/// One answer of the peer: a success, or a driver error with these labels.
type Answer = Result<(), &'static [&'static str]>;

/// What the application and its database answer. The last answer of each list repeats.
struct Script {
    /// The error of each session that does not open, before all others open.
    refused: Vec<Error>,
    fences: Vec<Answer>,
    /// The refusal of the fence itself, after its read.
    domain: Option<SandboxStoreError>,
    commits: Vec<Answer>,
    /// How many Agent rows the write matches.
    matched: i32,
    stored: bool,
    admitted: bool,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            refused: vec![],
            fences: vec![Ok(())],
            domain: None,
            commits: vec![Ok(())],
            matched: 1,
            stored: false,
            admitted: false,
        }
    }
}

/// The store of the application: it opens the sessions and fences the Agent.
struct Application {
    peer: Peer,
    refused: Mutex<VecDeque<Error>>,
    domain: Mutex<Option<SandboxStoreError>>,
    admitted: bool,
    opened: AtomicUsize,
    /// The counter of each admission that was given back.
    released: Mutex<Vec<Arc<AtomicUsize>>>,
}

fn open<'a>(
    store: &'a Application,
    agent: &'a AgentId,
) -> BoxFuture<'a, Result<AdmittedSession, Error>> {
    Box::pin(async move {
        assert_eq!(agent.as_str(), "agt_fixture");
        store.opened.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = store.refused.lock().unwrap().pop_front() {
            return Err(error);
        }
        let session = store.peer.client.start_session().await?;
        let session = GuardedSession::new(session, false);
        if !store.admitted {
            return Ok((session, None));
        }
        let mut released = store.released.lock().unwrap();
        let earlier = released.iter().map(|count| count.load(Ordering::SeqCst));
        assert_eq!(earlier.sum::<usize>(), released.len());
        let (permit, count) = permit("worker", 7);
        released.push(count);
        let admission = AdmittedTransaction::new(permit, &session);
        Ok((session, Some(admission)))
    })
}

fn fence<'a>(
    store: &'a Application,
    agent: &'a AgentId,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(async move {
        assert_eq!(agent.as_str(), "agt_fixture");
        let permit = admitted_permit_id(session.id());
        assert_eq!(permit, store.admitted.then_some(7));
        if let Some(count) = store.released.lock().unwrap().last() {
            assert_eq!(count.load(Ordering::SeqCst), 0);
        }
        let database = store.peer.client.database("peer_fixture");
        let fences = database.collection::<Document>("fence");
        let read = fences.find_one(doc! {}).session(session).await;
        read.map_err(ApplyError::Driver)?;
        match store.domain.lock().unwrap().take() {
            Some(refusal) => Err(ApplyError::Domain(refusal)),
            None => Ok(()),
        }
    })
}

/// How one confirmation ended.
struct Ended {
    answer: Result<(), OwnershipError>,
    opened: usize,
    released: usize,
    steps: Vec<String>,
}

impl Ended {
    fn count(&self, step: &str) -> usize {
        self.steps.iter().filter(|name| *name == step).count()
    }

    fn unavailable(self) -> String {
        match self.answer {
            Err(OwnershipError::Unavailable(text)) => text,
            other => panic!("{other:?}"),
        }
    }
}

fn next(answers: &Mutex<VecDeque<Answer>>) -> Answer {
    let mut answers = answers.lock().unwrap();
    let first = answers[0];
    if answers.len() > 1 {
        answers.pop_front();
    }
    first
}

async fn settle(script: Script) -> Ended {
    let confirmation = confirmation().await;
    let (fences, commits) = (script.fences, script.commits);
    let (fences, commits) = (Mutex::new(fences.into()), Mutex::new(commits.into()));
    let peer = Peer::start(move |command| {
        let refused = |labels: &[&str]| {
            Some(doc! {
                "ok": 0, "code": 13_i32, "codeName": "Fixture", "errmsg": "fixture failure",
                "errorLabels": labels.to_vec(),
            })
        };
        match command.get_str("find").ok() {
            Some("fence") => match next(&fences) {
                Ok(()) => found(command, vec![]),
                Err(labels) => refused(labels),
            },
            Some(_) => {
                let row = script.stored.then(|| doc! {"_id": "agt_fixture"});
                found(command, row.into_iter().collect())
            }
            None if command.contains_key("commitTransaction") => match next(&commits) {
                Ok(()) => None,
                Err(labels) => refused(labels),
            },
            None if command.get_str("update").ok() == Some("agents") => {
                Some(doc! {"ok": 1, "n": script.matched, "nModified": script.matched})
            }
            None => None,
        }
    })
    .await;
    let store = Application {
        refused: Mutex::new(script.refused.into()),
        domain: Mutex::new(script.domain),
        admitted: script.admitted,
        opened: AtomicUsize::new(0),
        released: Mutex::default(),
        peer,
    };
    let core = store.peer.store();
    let answer = settle_confirmation(&ClaimedPark {
        store: &store,
        core: &core,
        agent: &AgentId("agt_fixture".into()),
        confirmation: &confirmation,
        open,
        fence,
    })
    .await;
    let steps = store.peer.sent().into_iter().map(|command| {
        let (name, value) = command.iter().next().unwrap();
        match name.as_str() {
            "find" | "update" => format!("{name} {}", value.as_str().unwrap()),
            _ => name.clone(),
        }
    });
    let released = store.released.lock().unwrap();
    let released = released.iter().map(|count| count.load(Ordering::SeqCst));
    Ended {
        answer,
        opened: store.opened.load(Ordering::SeqCst),
        released: released.sum(),
        steps: steps.collect(),
    }
}

#[tokio::test]
async fn retries_write_conflict_and_commit_retry_with_abort_guard() {
    let ended = settle(Script {
        refused: vec![driver_error(112, TRANSIENT)],
        fences: vec![Err(TRANSIENT), Ok(())],
        commits: vec![Err(TRANSIENT), Ok(())],
        ..Script::default()
    })
    .await;
    assert_eq!(ended.answer, Ok(()));
    assert_eq!(ended.opened, 4);
    let whole = [
        "find fence",
        "update sandboxes",
        "update agents",
        "commitTransaction",
    ];
    let first = ["find fence", "abortTransaction"];
    assert_eq!(ended.steps, [&first[..], &whole, &whole].concat());
}

#[tokio::test]
async fn unknown_commit_reconciles_by_readback_without_retrying() {
    for stored in [true, false] {
        let ended = settle(Script {
            commits: vec![Err(UNKNOWN)],
            stored,
            ..Script::default()
        })
        .await;
        let answer = if stored {
            Ok(())
        } else {
            Err(OwnershipError::Stale)
        };
        assert_eq!(ended.answer, answer);
        assert_eq!((ended.opened, ended.count("abortTransaction")), (1, 0));
        assert_eq!(ended.count("update agents"), 1);
        assert_eq!(ended.count("find agents"), 1);
        assert_eq!(ended.steps.last().unwrap(), "find agents");
    }
}

#[tokio::test]
async fn stale_domain_and_exhaustion_abort_and_do_not_spin() {
    let stale = settle(Script {
        matched: 0,
        ..Script::default()
    })
    .await;
    assert_eq!(stale.answer, Err(OwnershipError::Stale));
    assert_eq!((stale.opened, stale.count("abortTransaction")), (1, 1));

    let conflict = settle(Script {
        domain: Some(SandboxStoreError::Conflict),
        ..Script::default()
    })
    .await;
    assert_eq!(conflict.steps, ["find fence", "abortTransaction"]);
    assert_eq!(conflict.opened, 1);
    assert!(matches!(
        conflict.answer,
        Err(OwnershipError::Unavailable(_))
    ));

    let exhausted = settle(Script {
        fences: vec![Err(TRANSIENT)],
        ..Script::default()
    })
    .await;
    assert_eq!(exhausted.opened, TRANSACTION_ATTEMPTS);
    assert_eq!(exhausted.count("abortTransaction"), TRANSACTION_ATTEMPTS);
    assert!(exhausted.unavailable().ends_with("did not settle"));
}

#[tokio::test]
async fn only_a_transient_start_is_repeated() {
    assert!(start_repeats(true));
    assert!(!start_repeats(false));
    for labels in [&[][..], &[TRANSIENT[0], UNKNOWN[0]]] {
        let error = driver_error(112, labels);
        let text = error.to_string();
        let ended = settle(Script {
            refused: vec![error],
            ..Script::default()
        })
        .await;
        assert_eq!(ended.opened, 1);
        assert!(ended.steps.is_empty());
        assert_eq!(ended.unavailable(), text);
    }
}

/// A work fence that refuses the first start of a transaction.
struct RefusedOnce(Mutex<Option<Error>>);

impl PublicationFence for RefusedOnce {
    fn fence<'a>(&'a self, _: &'a mut ClientSession) -> BoxFuture<'a, Result<(), Error>> {
        let refused = self.0.lock().unwrap().take();
        Box::pin(async move { refused.map_or(Ok(()), Err) })
    }
}

#[tokio::test]
async fn an_admission_is_held_for_one_transaction() {
    // Each end gives the admission back: a commit, an abort and a start that failed.
    let script = || Script {
        fences: vec![Err(TRANSIENT), Ok(())],
        admitted: true,
        ..Script::default()
    };
    let ended = settle(script()).await;
    assert_eq!(ended.answer, Ok(()));
    assert_eq!((ended.opened, ended.released), (2, 2));
    let refused = RefusedOnce(Mutex::new(Some(driver_error(112, TRANSIENT))));
    let ended = publication_scope(Arc::new(refused), settle(script())).await;
    assert_eq!(ended.answer, Ok(()));
    assert_eq!((ended.opened, ended.released), (3, 3));
    let unknown = settle(Script {
        commits: vec![Err(UNKNOWN)],
        ..script()
    })
    .await;
    assert_eq!(unknown.answer, Err(OwnershipError::Stale));
    assert_eq!(unknown.released, unknown.opened);
}

#[test]
fn every_write_result_has_its_name() {
    let driver = |labels: &[&str]| Err(ApplyError::Driver(driver_error(112, labels)));
    let both = [
        TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    ];
    for (result, name, step) in [
        (Ok(true), Applied::Written, AppliedStep::Commit),
        (Ok(false), Applied::Unchanged, AppliedStep::Stale),
        (driver(&both[..1]), Applied::Transient, AppliedStep::Repeat),
        (driver(&both[1..]), Applied::Refused, AppliedStep::Fail),
        (driver(&both), Applied::Refused, AppliedStep::Fail),
        (driver(&[]), Applied::Refused, AppliedStep::Fail),
        (
            Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            Applied::Refused,
            AppliedStep::Fail,
        ),
    ] {
        assert_eq!(Applied::from(&result), name);
        assert_eq!(applied_step(name), step);
    }
}

#[test]
fn every_commit_result_has_its_step() {
    let committed = commit_step::<u8>(CommitResolution::Committed);
    assert_eq!(committed, CommitStep::Confirmed);
    assert_eq!(commit_step(CommitResolution::Retry(1)), CommitStep::Repeat);
    let unknown = commit_step(CommitResolution::Unknown(2));
    assert_eq!(unknown, CommitStep::ReadBack);
    assert_eq!(
        commit_step(CommitResolution::Failed(3)),
        CommitStep::Fail(3)
    );
}

#[tokio::test]
async fn a_refused_write_keeps_its_text() {
    let domain = settle(Script {
        domain: Some(SandboxStoreError::Conflict),
        ..Script::default()
    })
    .await;
    let text = SandboxStoreError::Conflict.to_string();
    assert_eq!(domain.unavailable(), text);
    let driver = settle(Script {
        fences: vec![Err(&[])],
        ..Script::default()
    })
    .await;
    assert_eq!((driver.opened, driver.count("abortTransaction")), (1, 1));
    let hidden = driver.unavailable();
    let category = SandboxStoreError::Unavailable(String::new()).to_string();
    assert!(hidden.starts_with(&category) && hidden.contains("fixture failure"));

    // A failed commit is neither aborted nor read back.
    let failed = settle(Script {
        commits: vec![Err(&[])],
        stored: true,
        ..Script::default()
    })
    .await;
    assert_eq!((failed.opened, failed.count("abortTransaction")), (1, 0));
    assert_eq!(failed.count("find agents"), 0);
    let text = failed.unavailable();
    assert!(text.contains("fixture failure") && !text.starts_with(&category));
}
