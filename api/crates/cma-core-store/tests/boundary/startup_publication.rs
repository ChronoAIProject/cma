//! A started Agent is published in one transaction, and its receipt answers an unknown commit.
use super::{
    command_row_authority::command,
    mongo_peer::{found, Peer},
    startup_ready::{claim, proof, sent_row, AT},
};
use cma_core_store::{
    agent_log_segments::{
        startup_failure::claim::StartupHierarchy, transaction_scope::TransactionScope,
    },
    agent_worker_transaction::{
        startup_publication::{rules::*, *},
        startup_ready::{rules::ReadyAnswer, FinishSteps},
        startup_source::{StartupSnapshot, StartupSource},
        startup_write::StartupReadyWrite,
    },
    guarded::{GuardedWriteError, TransitionOutcome},
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{AgentStartupClaim, AgentStartupPublication as Answer, SandboxStoreError},
    Agent, AgentStatus, SandboxEvent,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

/// An application that reports its steps in their order.
struct Application {
    source: Mutex<Option<StartupSource>>,
    written: TransitionOutcome,
    receipt: fn() -> Result<Answer, GuardedWriteError>,
    calls: Mutex<Vec<&'static str>>,
}

impl Application {
    fn on(source: StartupSource) -> Self {
        Self {
            source: Mutex::new(Some(source)),
            written: TransitionOutcome::Applied,
            receipt: || Ok(Answer::Replayed),
            calls: Mutex::default(),
        }
    }

    fn call(&self, name: &'static str) {
        self.calls.lock().unwrap().push(name);
    }

    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
}

fn read_source<'a>(
    application: &'a Application,
    (claim, proved): ClaimedOpen<'a>,
    _: &'a mut ClientSession,
) -> BoxFuture<'a, Result<StartupSource, GuardedWriteError>> {
    application.call("source");
    assert_eq!(proved, &proof(claim));
    let source = application.source.lock().unwrap().take().unwrap();
    Box::pin(async { Ok(source) })
}

fn write<'a>(
    application: &'a Application,
    write: StartupReadyWrite<'a>,
    _: &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<TransitionOutcome, GuardedWriteError>> {
    application.call("write");
    assert_eq!(write.row, &sent_row(write.claim));
    assert_eq!(write.current, &write.claim.agent);
    assert_eq!(write.next.status, AgentStatus::Ready);
    assert_eq!(write.logs[1].seq, write.next.conversation.last_seq);
    Box::pin(async { Ok(application.written) })
}

fn end_sign_in<'a>(
    application: &'a Application,
    ended: SignedIn<'a>,
    _: &'a mut TransactionScope<'_>,
) -> BoxFuture<'a, Result<(), GuardedWriteError>> {
    application.call("sign-in");
    assert_eq!(ended.sandbox.id, ended.next.sandbox_id);
    assert_eq!(ended.current.status, AgentStatus::Starting);
    assert_eq!(ended.next.status, AgentStatus::Ready);
    assert_eq!(ended.lease.op_fence, 1);
    Box::pin(async { Ok(()) })
}

const STEPS: ReadySteps<Application> = ReadySteps {
    read_source,
    check_skills: |_, _| Ok(()),
    write,
    end_sign_in,
    finish: FinishSteps {
        append_event: |application, (sandbox, at), kind, _| {
            application.call("event");
            let event = SandboxEvent {
                sandbox_id: sandbox.clone(),
                seq: 7,
                appended_at: at.into(),
                kind,
            };
            Box::pin(async { Ok(event) })
        },
        release: |application, _, _, _| {
            application.call("release");
            Box::pin(async { Ok(()) })
        },
    },
};

/// A claimed startup that waits with its first command.
fn waiting() -> AgentStartupClaim {
    let mut claim = claim();
    claim.first_command = Some(command().receipt);
    claim
}

fn fresh(claim: &AgentStartupClaim, row: Document) -> StartupSource {
    StartupSource::Fresh(Box::new(StartupSnapshot {
        row,
        current: claim.agent.clone(),
        hierarchy: StartupHierarchy {
            sandbox: claim.sandbox.clone(),
            sandbox_fence: None,
            workspace: claim.workspace.clone(),
            workspace_fence: None,
            worktree: claim.worktree.clone(),
        },
    }))
}

/// Publish on a server where the write to one collection matches nothing.
async fn publish(
    application: &Application,
    claim: &AgentStartupClaim,
    misses: Option<&'static str>,
) -> ((Answer, bool), Vec<String>) {
    let peer = Peer::start(move |command| {
        if command.contains_key("find") {
            return found(command, vec![]);
        }
        let matched = i32::from(misses != Some(command.get_str("update").ok()?));
        Some(doc! {"ok": 1, "n": matched, "nModified": matched})
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let proof = proof(claim);
    let published = peer
        .store()
        .publish_ready((application, &STEPS), (claim, &proof), AT, &mut scope)
        .await;
    let sent = peer.sent();
    let writes = sent.iter().filter_map(|sent| sent.get_str("update").ok());
    (published.unwrap(), writes.map(Into::into).collect())
}

#[test]
fn a_publication_needs_its_open_and_a_time() {
    assert!(ready_asked(true, Some(7)));
    assert!(!ready_asked(false, Some(7)));
    assert!(!ready_asked(true, None));
    let claim = claim();
    let proved = proof(&claim);
    assert!(require_ready_request(&claim, &proved, AT).is_ok());
    let mut other = proved.clone();
    other.authority_fence += 1;
    for (proof, at) in [(&other, AT), (&proved, "yesterday"), (&other, "yesterday")] {
        assert!(matches!(
            require_ready_request(&claim, proof, at),
            Err(SandboxStoreError::InvalidTransaction(
                "invalid Agent startup proof"
            ))
        ));
    }
}

#[test]
fn only_a_released_lease_is_committed() {
    for (ended, commits) in [
        (None, false),
        (Some(ReadyAnswer::Committed), true),
        (Some(ReadyAnswer::Replayed), false),
        (Some(ReadyAnswer::Unresolved), false),
        (Some(ReadyAnswer::StaleFence), false),
        (Some(ReadyAnswer::Superseded), false),
    ] {
        assert_eq!(publication_committed(ended), commits, "{ended:?}");
    }
}

#[tokio::test]
async fn a_start_is_published_in_its_order() {
    let claim = waiting();
    let application = Application::on(fresh(&claim, sent_row(&claim)));
    let (published, writes) = publish(&application, &claim, None).await;
    assert_eq!(published, (Answer::Committed, true));
    let order = ["source", "write", "sign-in", "event", "release"];
    assert_eq!(application.calls(), order);
    assert_eq!(writes, ["worktrees", "agents"]);
}

#[tokio::test]
async fn a_refused_start_commits_nothing() {
    let claim = waiting();
    for answer in [
        Answer::StaleFence,
        Answer::Superseded,
        Answer::Replayed,
        Answer::Unresolved,
    ] {
        let application = Application::on(StartupSource::Refused(answer));
        let (published, writes) = publish(&application, &claim, None).await;
        assert_eq!(published, (answer, false));
        assert_eq!(application.calls(), ["source"]);
        assert!(writes.is_empty());
    }

    // The stored row does not hold the request that the proof names.
    let mut unsent = sent_row(&claim);
    unsent.remove("startup_open_payload");
    let application = Application::on(fresh(&claim, unsent));
    let (published, _) = publish(&application, &claim, None).await;
    assert_eq!(published, (Answer::Superseded, false));
    assert_eq!(application.calls(), ["source"]);

    for (written, answer) in [
        (TransitionOutcome::StaleFence, Answer::StaleFence),
        (TransitionOutcome::Superseded, Answer::Superseded),
    ] {
        let application = Application {
            written,
            ..Application::on(fresh(&claim, sent_row(&claim)))
        };
        let (published, writes) = publish(&application, &claim, None).await;
        assert_eq!(published, (answer, false));
        assert_eq!(application.calls(), ["source", "write"]);
        assert!(writes.is_empty());
    }

    // The lease is the last write. Without its release everything before it is given up.
    let application = Application::on(fresh(&claim, sent_row(&claim)));
    let (published, writes) = publish(&application, &claim, Some("agents")).await;
    assert_eq!(published, (Answer::Superseded, false));
    assert_eq!(writes, ["worktrees", "agents"]);
}

fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let damaged = || SandboxStoreError::Corrupt("fixture".into());
    row.get_str("fixture").map_err(|_| damaged())?;
    Ok(claim().agent)
}

const REREAD: RereadSteps<Application> = RereadSteps {
    read_agent,
    read_receipt: |application, (claim, proved), (row, current), _| {
        application.call("receipt");
        assert_eq!(proved, &proof(claim));
        assert_eq!(row.get_str("fixture").unwrap(), "agent");
        assert_eq!(current, &claim.agent);
        let answer = (application.receipt)();
        Box::pin(async { answer })
    },
};

/// Read back on a server that answers each read of the Agent with the next of these rows.
async fn reread(
    application: &Application,
    answers: [Option<Document>; 2],
) -> (Answer, Vec<Document>) {
    let reads = AtomicUsize::new(0);
    let peer = Peer::start(move |command| {
        command.get_str("find").ok()?;
        let row = answers.get(reads.fetch_add(1, Ordering::Relaxed))?;
        found(command, row.iter().cloned().collect())
    })
    .await;
    let claim = claim();
    let proof = proof(&claim);
    let source = (application, &REREAD);
    let answer = peer.store().reread_ready(source, (&claim, &proof)).await;
    (answer, peer.sent())
}

fn names(sent: &[Document]) -> Vec<&str> {
    let names = sent.iter().map(|sent| sent.keys().next().unwrap());
    names.map(String::as_str).collect()
}

#[tokio::test]
async fn a_start_is_read_back_from_its_receipt() {
    let row = |fence: i64| doc! {"_id": claim().agent.id.as_str(), "fixture": "agent", "op_lease": {"op_fence": fence}};
    let application = || Application::on(StartupSource::Refused(Answer::Superseded));
    let read = application();
    let (answer, sent) = reread(&read, [Some(row(1)), Some(row(1))]).await;
    assert_eq!(answer, Answer::Replayed);
    assert_eq!(read.calls(), ["receipt"]);
    assert_eq!(names(&sent), ["find", "find", "abortTransaction"]);
    let concern = sent[0].get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "snapshot");

    // A later fence answers without the receipt.
    let stale = application();
    let (answer, sent) = reread(&stale, [Some(row(2)), None]).await;
    assert_eq!(answer, Answer::StaleFence);
    assert!(stale.calls().is_empty());
    assert_eq!(names(&sent), ["find", "abortTransaction"]);

    // The row is gone after the fence was read.
    let gone = application();
    let (answer, _) = reread(&gone, [Some(row(1)), None]).await;
    assert_eq!(answer, Answer::Unresolved);
    assert!(gone.calls().is_empty());
}

#[test]
fn only_an_unknown_commit_is_read_back() {
    type Run = PublicationRun<u8, &'static str>;
    let end = |run: Run| publication_end(run);
    assert!(matches!(end(Run::Settled(7)), PublicationEnd::Answer(7)));
    let lost = end(Run::Unknown(7, "lost"));
    assert!(matches!(lost, PublicationEnd::Reread("lost")));
    let aborted = end(Run::Exhausted("aborted"));
    assert!(matches!(aborted, PublicationEnd::Exhausted("aborted")));
    assert!(matches!(end(Run::Deadline), PublicationEnd::Deadline));
}

#[tokio::test]
async fn an_unreadable_receipt_leaves_a_start_unresolved() {
    assert_eq!(reread_answer::<u8, u16>(Ok(1), 2), 1);
    assert_eq!(reread_answer::<u8, u16>(Err(7), 2), 2);
    let id = claim().agent.id;
    let row = doc! {"_id": id.as_str(), "fixture": "agent", "op_lease": {"op_fence": 1_i64}};
    let failed = Application {
        receipt: || Err(GuardedWriteError::Invalid("fixture".into())),
        ..Application::on(StartupSource::Refused(Answer::Superseded))
    };
    let (answer, sent) = reread(&failed, [Some(row.clone()), Some(row.clone())]).await;
    assert_eq!(answer, Answer::Unresolved);
    assert_eq!(names(&sent), ["find", "find", "abortTransaction"]);

    let mut damaged = row.clone();
    damaged.remove("fixture");
    let application = Application::on(StartupSource::Refused(Answer::Superseded));
    let (answer, _) = reread(&application, [Some(row), Some(damaged)]).await;
    assert_eq!(answer, Answer::Unresolved);
    assert!(application.calls().is_empty());
}
