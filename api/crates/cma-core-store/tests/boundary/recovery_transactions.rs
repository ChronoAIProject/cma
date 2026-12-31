//! The outcome of one capacity recovery transaction.
use super::mongo_peer::{found, Peer};
use super::store_errors::every_store_error;
use cma_core_store::{
    agent_capacity_recovery::{
        commit_result::RecoveryCommit,
        transactions::{error, finish, outcome},
    },
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
};
use layer2_core::sandbox::{
    agent_capacity_recovery::ports::{CommitOutcome, RecoveryError},
    store::SandboxStoreError,
};
use mongodb::bson::{doc, Document};

#[test]
fn every_storage_error_has_its_recovery_error() {
    for (name, sample) in every_store_error() {
        let expected = match name {
            "AgentLimitReached" => RecoveryError::WorkspaceCapacityFull { limit: 1, live: 1 },
            "Conflict" | "SequenceConflict" => RecoveryError::Conflict,
            "Corrupt" => RecoveryError::InvalidEvidence,
            _ => RecoveryError::Unavailable,
        };
        assert_eq!(
            error(TransactionLogError::Domain(sample)),
            expected,
            "{name}"
        );
    }
    let full = SandboxStoreError::AgentLimitReached { limit: 4, live: 6 };
    assert_eq!(
        error(TransactionLogError::Domain(full)),
        RecoveryError::WorkspaceCapacityFull { limit: 4, live: 6 }
    );
    let driver = mongodb::error::Error::custom("private detail");
    assert_eq!(
        error(TransactionLogError::Driver(driver)),
        RecoveryError::Unavailable
    );
}

#[test]
fn every_commit_keeps_its_name() {
    assert_eq!(
        outcome(RecoveryCommit::Recorded(7)),
        CommitOutcome::Recorded(7)
    );
    assert_eq!(
        outcome(RecoveryCommit::<u8>::KnownAbort),
        CommitOutcome::KnownAbort
    );
    assert_eq!(
        outcome(RecoveryCommit::<u8>::Unknown),
        CommitOutcome::Unknown
    );
}

/// The outcome of one attempt that has read once, and the commands after that read.
async fn attempt(
    commit: Document,
    result: Result<u8, TransactionLogError>,
) -> (Result<CommitOutcome<u8>, RecoveryError>, Vec<String>) {
    let peer = Peer::start(move |command| {
        if command.contains_key("commitTransaction") {
            return Some(commit.clone());
        }
        command
            .contains_key("find")
            .then(|| found(command, vec![]))?
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let rows = peer
        .client
        .database("peer_fixture")
        .collection::<Document>("agents");
    assert!(scope.find_one(&rows, doc! {}).await.unwrap().is_none());
    peer.sent();
    let outcome = finish(scope.release(), result).await;
    let sent = peer.sent();
    let names = sent.iter().map(|command| command.keys().next().unwrap());
    (outcome, names.cloned().collect())
}

#[tokio::test]
async fn only_a_resolved_commit_gives_the_result() {
    let (recorded, sent) = attempt(doc! {"ok": 1}, Ok(7)).await;
    assert_eq!(recorded, Ok(CommitOutcome::Recorded(7)));
    assert_eq!(sent, ["commitTransaction"]);

    let aborted = doc! {
        "ok": 0, "code": 251_i32, "codeName": "NoSuchTransaction", "errmsg": "aborted",
        "errorLabels": ["TransientTransactionError"],
    };
    let (aborted, sent) = attempt(aborted, Ok(7)).await;
    assert_eq!(aborted, Ok(CommitOutcome::KnownAbort));
    assert_eq!(sent, ["commitTransaction"]);

    let refused = doc! {"ok": 0, "code": 13_i32, "codeName": "Unauthorized", "errmsg": "refused"};
    let (unknown, sent) = attempt(refused, Ok(7)).await;
    assert_eq!(unknown, Ok(CommitOutcome::Unknown));
    assert_eq!(sent, ["commitTransaction"]);
}

#[tokio::test]
async fn a_refused_attempt_is_aborted_and_never_committed() {
    let refused = Err(SandboxStoreError::Conflict.into());
    let (outcome, sent) = attempt(doc! {"ok": 1}, refused).await;
    assert_eq!(outcome, Err(RecoveryError::Conflict));
    assert_eq!(sent, ["abortTransaction"]);
}
