use cma_core_store::transaction_terminal::publication::{
    commit_observed, confirm_precommit_abort, publication_scope, start_read_first_transaction,
    start_transaction_with_phase, CommitOutcome, PublicationFence, WorkFenceAbort,
};
use cma_core_store::transaction_terminal::publication_rules::{
    commit_admission, fence_cleanup, precommit_refusal, CommitAdmission, FenceCleanup,
};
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
    let mut session = local_session().await;
    // Outside a scope the start sends nothing, so it needs no server.
    start_read_first_transaction(&mut session).await.unwrap();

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
async fn an_unreached_server_refuses_at_the_snapshot_barrier() {
    let fence = Arc::new(Fence::default());
    let mut session = local_session().await;
    let refused = publication_scope(Arc::clone(&fence) as _, async {
        start_transaction_with_phase(&mut session, WorkFenceAbort::ConfirmWriteConflict).await
    })
    .await
    .err()
    .unwrap();
    assert_eq!(refused.phase, "snapshot_barrier");
    assert!(!refused.confirmed_fence_abort);
    assert!(cma_kit_mongo::transactions::server_selection_failed(
        &refused.error
    ));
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
    session.start_transaction().await.unwrap();
    assert!(!confirm_precommit_abort(&mut session).await);
}
