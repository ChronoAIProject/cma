use cma_core_store::transaction_terminal::publication::{
    commit_observed, confirm_precommit_abort, publication_scope, start_read_first_transaction,
    start_transaction_with_phase, CommitOutcome, PublicationFence, WorkFenceAbort,
};
use cma_core_store::transaction_terminal::publication_rules::{
    barrier_cleanup, commit_admission, commit_is_unknown, fence_cleanup, first_read,
    precommit_refusal, BarrierCleanup, CommitAdmission, FenceCleanup, FirstRead,
};
use cma_kit_mongo::transactions::{server_selection_failed, CommitFailure};
use mongodb::{error::Error, options::ClientOptions, Client, ClientSession};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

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

#[test]
fn only_an_unknown_commit_is_counted() {
    for (reply, unknown) in [
        (Ok(()), false),
        (Err(CommitFailure::Unknown("no reply")), true),
        (Err(CommitFailure::Transient("again")), false),
        (Err(CommitFailure::Failed("refused")), false),
    ] {
        assert_eq!(commit_is_unknown(&reply), unknown);
    }
}

#[tokio::test]
async fn an_unanswered_abort_is_not_confirmed() {
    let mut session = local_session().await;
    assert!(session.start_transaction().await.is_err());
    assert!(!confirm_precommit_abort(&mut session).await);
}
