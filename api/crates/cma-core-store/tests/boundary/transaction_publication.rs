use cma_core_store::transaction_terminal::publication::{
    abort_with_activity, commit_observed, confirm_precommit_abort, publication_scope,
    start_read_first_transaction, start_transaction, start_transaction_with_activity,
    start_transaction_with_phase, CommitOutcome, PublicationFence, WorkFenceAbort,
};
use cma_core_store::transaction_terminal::publication_rules::{
    barrier_cleanup, commit_admission, fence_cleanup, first_read, precommit_refusal,
    BarrierCleanup, CommitAdmission, FenceCleanup, FirstRead,
};
use cma_kit_mongo::transactions::{driver_code, server_selection_failed};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    options::ClientOptions,
    Client, ClientSession,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use super::played_server::{aborted, refused, sent, start, take, uncertain};

#[derive(Default)]
struct Fence(AtomicUsize);

impl PublicationFence for Fence {
    fn fence<'a>(
        &'a self,
        _session: &'a mut ClientSession,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Error>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

async fn local_session() -> ClientSession {
    let mut options = ClientOptions::parse("mongodb://127.0.0.1:1").await.unwrap();
    options.server_selection_timeout = Some(Duration::from_millis(20));
    Client::with_options(options)
        .unwrap()
        .start_session()
        .await
        .unwrap()
}

#[tokio::test]
async fn only_a_scoped_start_sends_the_barrier_read() {
    assert!(matches!(first_read(true), FirstRead::Barrier));
    assert!(matches!(first_read(false), FirstRead::Caller));

    // The driver selects a server at the start, so neither start opens without one.
    let mut session = local_session().await;
    let refused = start_read_first_transaction(&mut session).await;
    assert!(server_selection_failed(&refused.unwrap_err()));

    let fence = Arc::new(Fence::default());
    let mut scoped = local_session().await;
    let refused = publication_scope(Arc::clone(&fence) as _, async {
        start_read_first_transaction(&mut scoped).await
    })
    .await;
    assert!(refused.is_err());
    assert_eq!(fence.0.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_unreached_server_refuses_before_the_fence() {
    assert!(matches!(barrier_cleanup(true), BarrierCleanup::NothingSent));
    assert!(matches!(barrier_cleanup(false), BarrierCleanup::Abort));

    let fence = Arc::new(Fence::default());
    let mut session = local_session().await;
    let refused = publication_scope(Arc::clone(&fence) as _, async {
        start_transaction_with_phase(&mut session, WorkFenceAbort::ConfirmWriteConflict).await
    })
    .await
    .err()
    .unwrap();
    assert_eq!(refused.phase, "transaction_start");
    assert!(!refused.confirmed_fence_abort);
    assert!(server_selection_failed(&refused.error));
    assert_eq!(fence.0.load(Ordering::SeqCst), 0);
}

#[test]
fn fence_confirmation_needs_the_request_and_a_write_conflict() {
    for (requested, conflict, confirms) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
        (false, false, false),
    ] {
        assert_eq!(
            matches!(
                fence_cleanup(requested, conflict),
                FenceCleanup::ConfirmAbort
            ),
            confirms
        );
    }
}

#[tokio::test]
async fn a_refused_commit_keeps_custody_until_its_abort_is_known() {
    assert!(matches!(
        commit_admission(None::<&str>),
        CommitAdmission::Send
    ));
    assert!(matches!(
        commit_admission(Some("expired")),
        CommitAdmission::AbortUnsent("expired")
    ));
    assert_eq!(
        precommit_refusal::<_, &str>("expired", Ok(())),
        Ok("expired")
    );
    assert_eq!(
        precommit_refusal("expired", Err("no reply")),
        Err("no reply")
    );

    let mut unknown = 0;
    let mut session = local_session().await;
    let outcome = commit_observed(&mut session, || unknown += 1).await;
    assert!(matches!(outcome, CommitOutcome::Failed(_)));
    assert_eq!(unknown, 0);
}

#[tokio::test]
async fn an_unanswered_abort_is_not_confirmed() {
    let mut session = local_session().await;
    assert!(session.start_transaction().await.is_err());
    assert!(!confirm_precommit_abort(&mut session).await);
}

#[tokio::test]
async fn only_a_used_transaction_sends_an_abort() {
    let (mut options, server) = super::played_server::options().await;
    options.default_database = None;
    let client = Client::with_options(options).unwrap();
    let mut session = client.start_session().await.unwrap();

    let (barrier_sent, fence_ran) =
        start_transaction_with_activity(&mut session, WorkFenceAbort::BestEffort)
            .await
            .ok()
            .unwrap();
    assert_eq!((barrier_sent, fence_ran), (false, false));
    abort_with_activity(&mut session, barrier_sent, fence_ran, false)
        .await
        .unwrap();
    assert!(take(&server).is_empty());

    for (barrier, fence, stage, command_name, refuse_abort) in [
        (true, false, false, "aggregate", true),
        (false, true, false, "find", true),
        (false, false, true, "find", true),
        (false, false, true, "find", false),
    ] {
        let (mut options, server) = super::played_server::options().await;
        if !barrier {
            options.default_database = None;
        }
        let client = Client::with_options(options).unwrap();
        let mut session = client.start_session().await.unwrap();
        let rows = client
            .database(super::played_server::DATABASE)
            .collection::<Document>("rows");
        let start = start_transaction_with_activity(&mut session, WorkFenceAbort::BestEffort);
        let (barrier_sent, fence_ran) = if fence {
            publication_scope(Arc::new(ReadingFence(rows.clone())), start).await
        } else {
            start.await
        }
        .ok()
        .unwrap();
        assert_eq!((barrier_sent, fence_ran), (barrier, fence));
        if stage {
            rows.find_one(doc! {}).session(&mut session).await.unwrap();
        }
        let commands = take(&server);
        assert_eq!(commands.len(), 1);
        let opened = &commands[0];
        assert!(opened.contains_key(command_name));
        assert_eq!(opened.get_bool("startTransaction"), Ok(true));

        if refuse_abort {
            // The convenience abort can suppress this reply. Verify that both
            // initial commands and caller staging require an explicit answer.
            server.lock().unwrap().aborts.push_back(refused());
        }
        let result = abort_with_activity(&mut session, barrier_sent, fence_ran, stage).await;
        if refuse_abort {
            assert_eq!(driver_code(&result.unwrap_err()), Some(13));
        } else {
            result.unwrap();
        }
        let commands = take(&server);
        let abort = commands
            .first()
            .expect("the used transaction sends its abort");
        assert!(abort.contains_key("abortTransaction"));
        assert_eq!(abort.get("lsid"), opened.get("lsid"));
        assert_eq!(abort.get("txnNumber"), opened.get("txnNumber"));
        assert_ne!(abort.get_bool("startTransaction"), Ok(true));
    }
}

struct ReadingFence(mongodb::Collection<Document>);

impl PublicationFence for ReadingFence {
    fn fence<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { self.0.find_one(doc! {}).session(session).await.map(|_| ()) })
    }
}

struct ObservedFence {
    sessions: std::sync::Mutex<Vec<Document>>,
    refuse: bool,
}

impl PublicationFence for ObservedFence {
    fn fence<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.sessions.lock().unwrap().push(session.id().clone());
            if self.refuse {
                return Err(Error::custom("fixture fence refused"));
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn a_scoped_start_runs_the_original_fence_once() {
    let (client, server) = start().await;
    let mut ordinary = client.start_session().await.unwrap();
    start_transaction(&mut ordinary).await.unwrap();
    assert_eq!(sent(&server), ["aggregate"]);

    for refuse in [false, true] {
        let fence = Arc::new(ObservedFence {
            sessions: std::sync::Mutex::new(Vec::new()),
            refuse,
        });
        let mut session = client.start_session().await.unwrap();
        let expected = session.id().clone();
        let result = publication_scope(Arc::clone(&fence) as _, async {
            start_transaction_with_phase(&mut session, WorkFenceAbort::BestEffort).await
        })
        .await;
        let commands = take(&server);
        assert_eq!(commands[0].get_document("lsid").unwrap(), &expected);
        assert!(commands[0].contains_key("aggregate"));
        assert_eq!(&*fence.sessions.lock().unwrap(), &[expected]);
        if refuse {
            let failure = result.err().unwrap();
            assert_eq!(failure.phase, "work_fence");
            assert_eq!(
                failure.error.get_custom::<&'static str>(),
                Some(&"fixture fence refused")
            );
            assert_eq!(commands.len(), 2);
            assert!(commands[1].contains_key("abortTransaction"));
            assert_eq!(commands[1].get("lsid"), commands[0].get("lsid"));
        } else {
            assert!(result.is_ok());
            assert_eq!(commands.len(), 1);
        }
        // Settle the driver state before checking the next transaction's commands.
        let _ = confirm_precommit_abort(&mut session).await;
        take(&server);
    }
    let _ = confirm_precommit_abort(&mut ordinary).await;
}

#[tokio::test]
async fn only_unknown_commit_attempts_notify_once() {
    for (replies, expected, notices) in [
        (vec![doc! {"ok": 1}], "committed", 0),
        (vec![aborted()], "retry", 0),
        (vec![refused()], "failed", 0),
        (vec![uncertain(), doc! {"ok": 1}], "committed", 1),
        (vec![uncertain(), uncertain(), refused()], "unknown", 2),
    ] {
        let (client, server) = start().await;
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let expected_commits = replies.len();
        server.lock().unwrap().commits.extend(replies);
        let mut observed = 0;
        let outcome = commit_observed(&mut session, || observed += 1).await;
        let label = match outcome {
            CommitOutcome::Committed => "committed",
            CommitOutcome::Retry(_) => "retry",
            CommitOutcome::Failed(_) => "failed",
            CommitOutcome::Unknown(_) => "unknown",
        };
        assert_eq!(label, expected);
        assert_eq!(observed, notices);
        let commands = take(&server);
        assert_eq!(commands.len(), expected_commits + 1);
        for commit in &commands[1..] {
            assert!(commit.contains_key("commitTransaction"));
            assert_eq!(commit.get("txnNumber"), commands[0].get("txnNumber"));
            assert_eq!(commit.get_document("lsid").unwrap(), session.id());
        }
    }
}
