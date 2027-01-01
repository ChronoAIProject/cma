//! The outcome of one capacity recovery transaction.
use super::adoption_store::PeerLog;
use super::mongo_peer::{found, Peer};
use super::recovery_authority::{granted, rows, stored_agent, Collections, ORDER};
use super::recovery_carrier_fixture::work;
use super::recovery_settlement::live_agents;
use super::store_errors::every_store_error;
use cma_core_store::{
    agent_capacity_recovery::{
        authority::{RecoveryAuthority, RecoveryStore},
        commit_result::RecoveryCommit,
        result_rules::ResultPhase,
        settlement::ClaimRequest,
        transactions::{rules::*, *},
        COLLECTION,
    },
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
};
use layer2_core::{
    resource_access::ResourceAccessSnapshot,
    sandbox::{
        agent_capacity_recovery::{
            ports::{CommitOutcome, RecoveryError},
            state::{
                ConfirmedNativeState, OriginalOpenReceipt, RecoveryClaim, RecoveryConfirmation,
                RecoveryRequest,
            },
        },
        store::SandboxStoreError,
    },
};
use mongodb::bson::{doc, Document};
use std::sync::LazyLock;

const NOW: &str = "2026-11-11T00:00:00Z";
const LATER: &str = "2026-11-11T00:01:00Z";

#[test]
fn every_storage_error_has_its_recovery_error() {
    for (name, sample) in every_store_error() {
        let expected = match name {
            "AgentLimitReached" => RecoveryError::WorkspaceCapacityFull { limit: 2, live: 2 },
            "CreditRestricted" => RecoveryError::CreditRestricted,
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

#[test]
fn new_work_needs_the_open_switch() {
    assert_eq!(admission_switch(true), Ok(()));
    assert_eq!(admission_switch(false), Err(Closed));
}

#[test]
fn an_absent_result_stays_unknown() {
    assert_eq!(accepted_answer(Some(7)), Accepted::Recorded(7));
    assert_eq!(accepted_answer(None::<u8>), Accepted::Unknown);
}

#[test]
fn a_claim_is_proposed_only_after_its_commit() {
    assert_eq!(claim_answer(RecoveryCommit::Recorded(7), 0), Ok(7));
    assert_eq!(claim_answer(RecoveryCommit::Unknown, 0), Ok(0));
    assert_eq!(claim_answer(RecoveryCommit::KnownAbort, 0), Err(Aborted));
}

#[test]
fn only_found_completed_work_is_a_repeated_completion() {
    for (phase, completed) in [
        (ResultPhase::Admitted, false),
        (ResultPhase::Attaching, false),
        (ResultPhase::Completed, true),
        (ResultPhase::Superseded, false),
    ] {
        assert_eq!(repeated_completion(phase, true), completed);
        assert!(!repeated_completion(phase, false));
    }
}

/// The Agent has accepted work, but the peer holds no result of it.
struct Unanswered;

impl RecoveryAuthority for Unanswered {
    fn snapshot(&self) -> &ResourceAccessSnapshot {
        static GRANTED: LazyLock<ResourceAccessSnapshot> = LazyLock::new(granted);
        &GRANTED
    }
    fn require(&self) -> Result<(), TransactionLogError> {
        Ok(())
    }
    fn require_request(&self, _: &RecoveryRequest) -> Result<(), TransactionLogError> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Call {
    Lookup,
    Reconcile,
    Claim,
    Complete,
    Retry,
}

/// The answer of one accepted call as a name, and its commands.
async fn accepted(call: Call) -> (String, Vec<String>) {
    let rows = rows();
    let peer = Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        let id = command.get_document("filter").unwrap().get_str("_id").ok();
        let matching = rows
            .iter()
            .filter(|(name, key, _)| *name == collection && Some(key.as_str()) == id);
        found(command, matching.map(|(_, _, row)| row.clone()).collect())
    })
    .await;
    let (log, core, collections) = (PeerLog::new(&peer), peer.store(), Collections::new(&peer));
    let store = RecoveryStore {
        log: log.logs(),
        core: &core,
        lineage: collections.records(),
    };
    let agent = stored_agent();
    let mut work = work();
    work.request.agent_id = agent.id.clone();
    work.request.creation_key = agent.creation_key.clone();
    work.request.creation_fingerprint = agent.creation_fingerprint.clone();
    work.target.agent_id = agent.id.clone();
    work.target.creation_key = agent.creation_key.clone();
    work.target.creation_fingerprint = agent.creation_fingerprint.clone();
    work.target.original_open = OriginalOpenReceipt::new(
        format!("agent:{}:open:v1", agent.id),
        "c".repeat(64),
        NOW.into(),
    );
    assert!(work.validate().is_ok(), "the work names its own Open");
    let held = RecoveryClaim { work, agent };
    let answer = match call {
        Call::Lookup => {
            let answer = lookup_accepted(&store, &Unanswered, &held.work.request).await;
            format!("{answer:?}")
        }
        Call::Reconcile => {
            let answer = reconcile(&store, &Unanswered, &held.work).await;
            format!("{answer:?}")
        }
        Call::Claim => {
            let input = ClaimRequest {
                authorized: &Unanswered,
                request: &held.work.request,
                holder: "worker",
                now: NOW,
                expires_at: LATER,
            };
            format!("{:?}", claim(&store, live_agents, input).await.err())
        }
        Call::Complete => {
            let confirmation = RecoveryConfirmation {
                operation_key: held.work.request.key().unwrap(),
                target: held.work.target.clone(),
                authority_fence: 8,
                native_state: ConfirmedNativeState::Idle,
            };
            let answer =
                complete(&store, live_agents, &Unanswered, &held, &confirmation, NOW).await;
            format!("{:?}", answer.err())
        }
        Call::Retry => {
            let answer = retry(&store, live_agents, &Unanswered, &held, NOW, LATER).await;
            format!("{:?}", answer.err())
        }
    };
    let steps = peer.sent().into_iter().map(|command| {
        let name = command.keys().next().unwrap().clone();
        command.get_str("find").map_or(name, str::to_owned)
    });
    (answer, steps.collect())
}

#[tokio::test]
async fn every_accepted_call_aborts_after_a_refusal() {
    for (call, expected) in [
        (Call::Lookup, "Ok(Unknown)"),
        (Call::Reconcile, "Ok(Unknown)"),
        (Call::Claim, "Some(Conflict)"),
        (Call::Complete, "Some(Conflict)"),
        (Call::Retry, "Some(Conflict)"),
    ] {
        let (answer, steps) = accepted(call).await;
        assert_eq!(answer, expected, "{call:?}");
        assert_eq!(steps[..7], ORDER, "{call:?}");
        assert_eq!(steps[7..], [COLLECTION, "abortTransaction"], "{call:?}");
    }
}
