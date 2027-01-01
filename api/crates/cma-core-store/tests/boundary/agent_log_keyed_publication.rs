use super::{
    agent_log_segment_readback::published,
    agent_startup_projection::{starting, AgentRows, StartedStore},
    scripted_server::{accepted, failure, found, matched, server, Commands},
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{
        digest,
        keyed::{
            append,
            append::{driver_fault, rules::*, sent, source, step_fault, Claimed},
            claim::Claim,
            Attempt,
        },
        publication::PublicationIdentity,
        transaction_scope::TransactionScope,
        writer_admission::AdmissionKind,
        TransactionLogError, HEADS,
    },
    sandbox_storage::agent_records::agent_document,
    transaction_terminal::publication::PrecommitRefusal,
};
use cma_kit_mongo::transactions::CommitResolution;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{AgentLogPublicationIdentity, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind,
};
use mongodb::{
    bson::{doc, serialize_to_document, Document},
    error::Error,
    ClientSession,
};
use std::sync::atomic::{AtomicUsize, Ordering};

const TIME: &str = "2026-12-31T00:00:00Z";
const ATTEMPT: &str = "keyed_publication_attempt_v1";

fn identity() -> AgentLogPublicationIdentity {
    AgentLogPublicationIdentity {
        key: "fixture-keyed".into(),
        fingerprint: [3; 32],
        appended_at: TIME.into(),
    }
}

fn operation() -> PublicationIdentity {
    PublicationIdentity {
        key: identity().key,
        fingerprint: digest::binary([3; 32]),
        appended_at: TIME.into(),
    }
}

fn message() -> AgentLogKind {
    AgentLogKind::AgentMessage {
        content: "answer".into(),
    }
}

/// The rows of an Agent whose log holds only its creation, and the end of a commit.
#[derive(Clone)]
struct Server {
    agent: Agent,
    row: Document,
    head: Document,
    created: Document,
    commit: Document,
}

impl Server {
    fn new(segmented: bool) -> Self {
        let (claim, _, created) = starting();
        let agent = claim.agent;
        let (head, _) = published(&agent);
        let mut row = agent_document(&agent).unwrap();
        if segmented {
            row.extend(doc! {
                "document_schema_version": 2_i64, "agent_log_format": "segmented_v1",
                "agent_log_incarnation": &head.incarnation, "agent_log_head_revision": head.revision,
            });
        }
        Self {
            agent,
            row,
            head: serialize_to_document(&head).unwrap(),
            created: log_document(&created).unwrap(),
            commit: accepted(),
        }
    }

    /// Every claim and release is stored. No claim is still there inside the publication.
    async fn start(self) -> (StartedStore, Commands) {
        let (client, commands) = server(move |name, command| match name {
            "find" => found(self.find(command)),
            "update" => matched(i32::from(!command.contains_key("autocommit"))),
            "commitTransaction" => self.commit.clone(),
            _ => accepted(),
        })
        .await;
        (StartedStore::on(client), commands)
    }

    fn find(&self, command: &Document) -> Option<Document> {
        let filter = command.get_document("filter").unwrap();
        match command.get_str("find").unwrap() {
            "agents" if filter.contains_key(ATTEMPT) => None,
            "agents" => Some(self.row.clone()),
            HEADS => Some(self.head.clone()),
            "agent_log" if filter.get_i64("seq").is_ok() => Some(self.created.clone()),
            _ => None,
        }
    }
}

/// What the commands did to the claim and to the transaction, in their order.
fn trace(commands: &Commands) -> Vec<&'static str> {
    let commands = commands.lock().unwrap();
    let step = |command: &Document| match command.keys().next()?.as_str() {
        "update" if command.contains_key("autocommit") => Some("consume"),
        "update" => {
            let updates = command.get_array("updates").unwrap();
            let change = updates[0].as_document().unwrap().get_document("u").unwrap();
            Some(if change.contains_key("$set") {
                "claim"
            } else {
                "release"
            })
        }
        "abortTransaction" => Some("abort"),
        "commitTransaction" => Some("commit"),
        _ => None,
    };
    let mut steps: Vec<_> = commands.iter().filter_map(step).collect();
    steps.dedup();
    steps
}

fn never<'a>(
    _: &'a StartedStore,
    _: &'a Agent,
    _: &'a [AgentLogEntry],
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    unreachable!("a message asks for no suggestions")
}

/// The application runs an append on another task.
fn sendable<T: Send>(value: T) -> T {
    value
}

fn answer<T>(result: Result<T, SandboxStoreError>, kept: &'static str) -> &'static str {
    match result {
        Ok(_) => kept,
        Err(SandboxStoreError::Conflict) => "conflict",
        Err(SandboxStoreError::NotFound) => "absent",
        Err(SandboxStoreError::Unavailable(_)) => "unavailable",
        Err(other) => panic!("{other:?}"),
    }
}

/// A server refused a command with these labels.
async fn labelled(labels: &[&str]) -> Error {
    let mut reply = failure(1, false);
    reply.insert("errorLabels", labels.to_vec());
    let (client, _) = server(move |_, _| reply.clone()).await;
    let database = client.database("cma");
    let command = database.run_command(doc! {"ping": 1});
    command.await.unwrap_err()
}

const UNKNOWN: &str = "UnknownTransactionCommitResult";
const TRANSIENT: &str = "TransientTransactionError";

/// The admission that the next entry of this Agent needs, and its position.
pub(super) async fn admission_of(segmented: bool) -> (Option<AdmissionKind>, u64) {
    let server = Server::new(segmented);
    let agent = server.agent.clone();
    let (store, _) = server.start().await;
    let read = source(store.logs(), &agent.id, &operation(), &message()).await;
    let (current, entry, admission) = read.unwrap();
    assert_eq!((current, entry.agent_id), (agent.clone(), agent.id));
    assert_eq!((entry.appended_at.as_str(), entry.kind), (TIME, message()));
    (admission, entry.seq)
}

#[tokio::test]
async fn an_append_ends_when_its_attempts_are_used() {
    let server = Server::new(true);
    let id = server.agent.id.clone();
    let (store, commands) = server.start().await;
    let locks = AtomicUsize::new(0);
    let writer = || async { locks.fetch_add(1, Ordering::SeqCst) };

    // A request that is not complete is refused before the writer lock.
    let mut invalid = identity();
    invalid.key.clear();
    let kind = message();
    let refused = append(store.logs(), writer(), &id, &invalid, &kind, never).await;
    assert!(matches!(refused, Err(SandboxStoreError::Corrupt(_))));
    assert_eq!(
        (locks.load(Ordering::SeqCst), commands.lock().unwrap().len()),
        (0, 0)
    );

    // The claim is stored before the publication starts and released after its abort.
    let identity = identity();
    let appended = append(store.logs(), writer(), &id, &identity, &kind, never);
    let Err(SandboxStoreError::Unavailable(text)) = sendable(appended).await else {
        panic!("an attempt without a claim was published")
    };
    assert!(text.contains("exhausted its known-abort retry budget"));
    assert_eq!(locks.load(Ordering::SeqCst), 1);
    let attempt = ["claim", "consume", "abort", "release"];
    assert_eq!(trace(&commands), attempt.repeat(5));
}

/// An entry whose claim is stored, in a transaction that has read.
async fn settle<T>(
    server: Server,
    end: impl AsyncFnOnce(&Claimed<'_, StartedStore, AgentRows>, &mut ClientSession) -> T,
) -> (T, Vec<&'static str>) {
    let agent = server.agent.clone();
    let (store, commands) = server.start().await;
    let operation = operation();
    let entry = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 2,
        appended_at: TIME.into(),
        kind: message(),
    };
    let claim = Claim::acquire(store.logs(), &agent, &operation, &entry).await;
    let claimed = Claimed {
        store: store.logs(),
        operation: &operation,
        entry: &entry,
        claim: claim.unwrap(),
    };
    let mut session = store.base.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let row = scope.find_one(&store.base.agents, doc! {"_id": agent.id.as_str()});
    assert!(row.await.unwrap().is_some());
    let ended = end(&claimed, scope.release()).await;
    (ended, trace(&commands))
}

const RELEASED: [&str; 3] = ["claim", "abort", "release"];
const KEPT: [&str; 2] = ["claim", "abort"];

#[tokio::test]
async fn a_failed_start_releases_only_a_known_abort() {
    let fault = |unknown, transient| DriverFault { unknown, transient };
    assert_eq!(start_end(fault(false, true), Some(3)), StartEnd::Again);
    assert_eq!(start_end(fault(false, false), Some(3)), StartEnd::Refuse(3));
    assert_eq!(start_end::<u8>(fault(false, false), None), StartEnd::Keep);
    assert_eq!(start_end(fault(true, false), Some(3)), StartEnd::Keep);

    let typed = || Error::custom(SandboxStoreError::Conflict);
    for (error, expected, released) in [
        (labelled(&[TRANSIENT]).await, "again", true),
        (typed(), "conflict", true),
        (labelled(&[]).await, "unavailable", false),
        (labelled(&[UNKNOWN, TRANSIENT]).await, "unavailable", false),
    ] {
        let (ended, trace) = settle(Server::new(true), async |claimed, _| {
            let client = &claimed.store.application.base.client;
            let session = client.start_session().await.unwrap();
            claimed.failed_start(session, error).await
        })
        .await;
        assert_eq!(answer(ended, "again"), expected);
        let expected: &[&str] = if released {
            &["claim", "release"]
        } else {
            &["claim"]
        };
        assert_eq!(trace, expected);
    }
}

#[tokio::test]
async fn a_failed_publication_keeps_only_an_unknown_result() {
    let fault = |unknown, transient| StepFault::Driver(DriverFault { unknown, transient });
    for step in [Step::Publish, Step::Enqueue] {
        assert_eq!(step_end(step, fault(true, false)), StepEnd::Keep);
        assert_eq!(step_end(step, fault(false, true)), StepEnd::Again);
        assert_eq!(step_end(step, fault(false, false)), StepEnd::Refuse);
        assert_eq!(step_end(step, StepFault::Refused), StepEnd::Refuse);
    }
    assert_eq!(step_end(Step::Publish, StepFault::Conflict), StepEnd::Again);
    assert_eq!(
        step_end(Step::Enqueue, StepFault::Conflict),
        StepEnd::Refuse
    );

    let domain = TransactionLogError::Domain;
    let driver = TransactionLogError::Driver;
    let errors = async || {
        [
            (domain(SandboxStoreError::Conflict), true),
            (domain(SandboxStoreError::NotFound), true),
            (driver(labelled(&[TRANSIENT]).await), true),
            (driver(labelled(&[]).await), true),
            (driver(labelled(&[UNKNOWN]).await), false),
        ]
    };
    let kept = |released| if released { &RELEASED[..] } else { &KEPT[..] };
    let published = ["again", "absent", "again", "unavailable", "unavailable"];
    for ((error, released), expected) in errors().await.into_iter().zip(published) {
        let (ended, trace) = settle(Server::new(true), async |claimed, session| {
            claimed.failed_publication(session, error).await
        })
        .await;
        assert!(!matches!(ended, Ok(Some(_))), "no receipt is stored");
        assert_eq!(
            (answer(ended, "again"), &*trace),
            (expected, kept(released))
        );
    }
    // A changed Agent never repeats its suggestions.
    let enqueued = ["conflict", "absent", "again", "unavailable", "unavailable"];
    for ((error, released), expected) in errors().await.into_iter().zip(enqueued) {
        let (ended, trace) = settle(Server::new(true), async |claimed, session| {
            claimed.failed_enqueue(session, error).await
        })
        .await;
        assert_eq!(
            (answer(ended, "again"), &*trace),
            (expected, kept(released))
        );
    }
}

#[tokio::test]
async fn a_commit_releases_only_a_known_abort() {
    let end = |commit| commit_end::<u8, u8>(Sent::Answered(commit));
    assert_eq!(end(CommitResolution::Committed), CommitEnd::Stored);
    assert_eq!(end(CommitResolution::Retry(3)), CommitEnd::Again);
    assert_eq!(end(CommitResolution::Unknown(3)), CommitEnd::ReadBack);
    assert_eq!(end(CommitResolution::Failed(3)), CommitEnd::Keep(3));
    assert_eq!(commit_end::<u8, u8>(Sent::Aborted(4)), CommitEnd::Refuse(4));
    let silent = commit_end::<u8, u8>(Sent::Unacknowledged(5));
    assert_eq!(silent, CommitEnd::Keep(5));

    let refused = |labels: &[&str]| {
        let mut reply = failure(1, false);
        reply.insert("errorLabels", labels.to_vec());
        reply
    };
    // A commit without an answer needs the time of its attempt before it is read back.
    for (commit, expected, released) in [
        (accepted(), "stored", false),
        (refused(&[TRANSIENT]), "again", true),
        (refused(&[UNKNOWN]), "unavailable", false),
        (refused(&[]), "unavailable", false),
    ] {
        let mut server = Server::new(true);
        server.commit = commit;
        let (mut next, publication) = (server.agent.clone(), published(&server.agent).1);
        next.conversation.last_seq = 2;
        let attempted = Attempt { next, publication };
        let (ended, trace) = settle(server, async |claimed, session| {
            let stored = claimed.commit(session, &attempted).await;
            stored.map(|entry| entry.map(|entry| assert_eq!(&entry, claimed.entry)))
        })
        .await;
        let kept = match &ended {
            Ok(Some(())) => "stored",
            _ => "again",
        };
        assert_eq!(answer(ended, kept), expected);
        let mut steps = vec!["claim", "commit"];
        steps.extend(released.then_some("release"));
        assert_eq!(trace, steps);
    }
}

#[tokio::test]
async fn a_fault_keeps_its_labels() {
    for (labels, unknown, transient) in [
        (&[][..], false, false),
        (&[TRANSIENT][..], false, true),
        (&[UNKNOWN][..], true, false),
        // An uncertain result never permits a new transaction.
        (&[UNKNOWN, TRANSIENT][..], true, false),
    ] {
        let fault = DriverFault { unknown, transient };
        let error = labelled(labels).await;
        assert_eq!(driver_fault(&error), fault, "{labels:?}");
        let seen = step_fault(&TransactionLogError::Driver(error));
        assert_eq!(seen, StepFault::Driver(fault));
    }
    let seen = |refusal| step_fault(&TransactionLogError::Domain(refusal));
    assert_eq!(seen(SandboxStoreError::Conflict), StepFault::Conflict);
    assert_eq!(
        seen(SandboxStoreError::SequenceConflict),
        StepFault::Refused
    );
    assert_eq!(seen(SandboxStoreError::NotFound), StepFault::Refused);
}

#[test]
fn a_commit_keeps_its_answer() {
    let error = |text: &str| Error::custom(text.to_owned());
    let text = |error: &Error| error.get_custom::<String>().unwrap().clone();
    let name = |commit| match sent(commit) {
        Sent::Answered(CommitResolution::Committed) => "committed".into(),
        Sent::Answered(CommitResolution::Retry(error)) => format!("retry {}", text(&error)),
        Sent::Answered(CommitResolution::Unknown(error)) => format!("unknown {}", text(&error)),
        Sent::Answered(CommitResolution::Failed(error)) => format!("failed {}", text(&error)),
        Sent::Aborted(refusal) => format!("aborted {refusal:?}"),
        Sent::Unacknowledged(error) => format!("silent {}", text(&error)),
    };
    assert_eq!(name(Ok(CommitResolution::Committed)), "committed");
    assert_eq!(name(Ok(CommitResolution::Retry(error("a")))), "retry a");
    assert_eq!(name(Ok(CommitResolution::Unknown(error("b")))), "unknown b");
    assert_eq!(name(Ok(CommitResolution::Failed(error("c")))), "failed c");
    let aborted = PrecommitRefusal::Aborted(SandboxStoreError::Conflict);
    assert_eq!(name(Err(aborted)), "aborted Conflict");
    let silent = PrecommitRefusal::AbortUnacknowledged(error("d"));
    assert_eq!(name(Err(silent)), "silent d");
}
