//! The status of a capacity recovery for a caller that was authorized before.
use super::adoption_store::PeerLog;
use super::agent_log_legacy_proof::agent_at;
use super::mongo_peer::{found, Peer};
use super::recovery_authority::{authorized, granted, rows, Collections, ORDER};
use cma_core_store::{
    agent_capacity_recovery::{
        authority::RecoveryStore,
        status::{read, StatusRequest},
        COLLECTION,
    },
    agent_log_segments::{
        transaction_scope::TransactionScope, writer_gate::COLLECTION as GATES, TransactionLogError,
    },
};
use layer2_core::{
    resource_access::{AccessDecision, ResourceCapability},
    sandbox::{
        agent_capacity_recovery::{
            commands::RecoveryStatus, state::RecoveryRequest, CapacityRecoveryContext,
        },
        store::SandboxStoreError,
    },
};
use mongodb::bson::doc;

const NOW: &str = "2026-11-11T00:00:00Z";

fn request() -> RecoveryRequest {
    let agent = agent_at(1);
    RecoveryRequest {
        agent_id: agent.id,
        creation_key: agent.creation_key,
        creation_fingerprint: agent.creation_fingerprint,
        failure_seq: 7,
        requested_at: NOW.into(),
    }
}

/// One status and the collections that were read. Without the right to operate the decision only shows.
async fn status(
    request: Option<&RecoveryRequest>,
    observe_cohort: bool,
    operates: bool,
) -> (Result<RecoveryStatus, TransactionLogError>, Vec<String>) {
    let rows = rows();
    let peer = Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        if collection == GATES {
            return Some(doc! {"ok": 0, "code": 13_i32, "errmsg": "gate refused"});
        }
        let id = command.get_document("filter").unwrap().get_str("_id").ok();
        let matching = rows
            .iter()
            .filter(|(name, key, _)| *name == collection && Some(key.as_str()) == id);
        found(command, matching.map(|(_, _, row)| row.clone()).collect())
    })
    .await;
    let (log, core, collections) = (PeerLog::new(&peer), peer.store(), Collections::new(&peer));
    let store = RecoveryStore {
        log: &log,
        core: &core,
        lineage: collections.records(),
    };
    let mut decision = authorized(granted()).await;
    if !operates {
        decision.decision = AccessDecision::guild_launch(ResourceCapability::Interact);
    }
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let input = StatusRequest {
        agent: &agent_at(1).id,
        request,
        now: NOW,
        observe_cohort,
    };
    let answer = read(&store, &decision, input, &mut scope).await;
    let sent = peer.sent();
    let reads = sent
        .iter()
        .map(|command| command.get_str("find").unwrap().to_owned());
    (answer, reads.collect())
}

#[tokio::test]
async fn a_status_without_a_recorded_result_shows_no_phase() {
    let granted = granted();
    let lineage = &granted.lineage;
    let disposition = CapacityRecoveryContext {
        agent: lineage.agent.as_ref().unwrap(),
        sandbox: &lineage.sandbox,
        workspace: lineage.workspace.as_ref().unwrap(),
        worktree: lineage.worktree.as_ref().unwrap(),
    }
    .classify(NOW);
    for (request, further) in [(None, vec![]), (Some(request()), vec![COLLECTION])] {
        let (answer, reads) = status(request.as_ref(), false, true).await;
        let status = answer.unwrap();
        assert_eq!(status.agent_id, agent_at(1).id);
        assert_eq!(status.disposition, disposition);
        assert_eq!((status.phase, status.attempts), (None, 0));
        assert_eq!((status.retry_at, status.operation_key), (None, None));
        assert_eq!(reads[..7], ORDER);
        assert_eq!(reads[7..], further);
    }
}

#[tokio::test]
async fn a_status_answers_only_the_original_creation() {
    type Change = fn(&mut RecoveryRequest);
    let changes: [(&str, Change); 4] = [
        ("Agent", |request| request.agent_id.0.push('x')),
        ("key", |request| request.creation_key.push('x')),
        ("fingerprint", |request| {
            request.creation_fingerprint = "e".repeat(64)
        }),
        ("no failure", |request| request.failure_seq = 1),
    ];
    for (case, change) in changes {
        let mut foreign = request();
        change(&mut foreign);
        let (answer, reads) = status(Some(&foreign), false, true).await;
        assert!(
            matches!(
                answer,
                Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
            ),
            "{case}"
        );
        assert_eq!(reads, ORDER, "{case}: refused before the result is read");
    }
}

#[tokio::test]
async fn a_status_needs_the_right_to_operate_before_its_reads() {
    let (answer, reads) = status(None, true, false).await;
    assert!(matches!(
        answer,
        Err(TransactionLogError::Domain(
            SandboxStoreError::InvalidTransaction(
                "current capacity recovery authorization is required"
            )
        ))
    ));
    assert!(reads.is_empty(), "{reads:?}");
}

#[tokio::test]
async fn only_a_status_without_a_request_asks_the_gate() {
    let request = request();
    for (request, observe, further) in [
        (None, true, vec![GATES]),
        (None, false, vec![]),
        (Some(&request), true, vec![COLLECTION]),
    ] {
        let (answer, reads) = status(request, observe, true).await;
        assert!(answer.is_ok(), "an unreadable gate changes no status");
        assert_eq!(reads[..7], ORDER);
        assert_eq!(reads[7..], further);
    }
}
